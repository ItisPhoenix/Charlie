
import json
import re
import uuid

import psycopg

from gateway import identity, namespace
from gateway_documents import DocumentHandler, pool

LIST = "/v1/private-facts/list"
WRITE = "/v1/private-facts/write"
OPERATION = "/v1/private-facts/operation"

class PrivateFactsHandler(DocumentHandler):
    def do_POST(self):
        if self.path not in (LIST, WRITE, OPERATION):
            return super().do_POST()

        try:
            claims = identity(
                self.headers.get("Authorization", "")
            )

            content_type = self.headers.get(
                "Content-Type", ""
            ).split(";")[0].strip()

            if content_type != "application/json":
                raise ValueError("JSON required")

            size = int(self.headers.get("Content-Length", "0"))

            if not 1 <= size <= 65536:
                raise ValueError("Invalid request size")

            body = json.loads(self.rfile.read(size))

            if not isinstance(body, dict):
                raise ValueError("Invalid JSON object")

            owner = namespace(claims, "private")

            if not re.fullmatch(r"pr_[0-9a-f]{64}", owner):
                raise PermissionError("Invalid private namespace")

            if self.path == LIST:
                return self._list_private(owner, body)
            if self.path == OPERATION:
                return self._recover_operation(owner, body)
            return self._write_private(owner, body)

        except PermissionError:
            return self.send(403, {"error": "Forbidden"})
        except (ValueError, KeyError, TypeError):
            return self.send(400, {"error": "Invalid request"})
        except psycopg.Error as error:
            if error.sqlstate in ("CD001", "CD002"):
                return self.send(
                    409, {"error": "Revision or operation conflict"}
                )

            if error.sqlstate == "CD003":
                return self.send(400, {"error": "Invalid operation"})

            return self.send(500, {"error": "Storage unavailable"})
        except Exception:
            return self.send(500, {"error": "Private memory unavailable"})

    def _recover_operation(self, owner, body):
        if set(body) != {"operation_id"}:
            raise ValueError("Invalid operation fields")
        operation = body["operation_id"]
        if (
            not isinstance(operation, str)
            or not re.fullmatch(r"[A-Za-z0-9_-]{8,128}", operation)
        ):
            raise ValueError("Invalid operation ID")

        with pool.connection() as conn:
            row = conn.execute(
                """
                SELECT fact_id, revision, outcome
                FROM charlie_mem0_stage.private_fact_operation_receipts
                WHERE namespace = %s AND operation_id = %s
                """,
                (owner, operation),
            ).fetchone()

        if row is None:
            return self.send(200, {"ok": True, "found": False})

        return self.send(200, {
            "ok": True, "found": True,
            "id": str(row[0]),
            "revision": row[1],
            "outcome": row[2],
        })

    def _list_private(self, owner, body):
        if not set(body).issubset({"after", "limit"}):
            raise ValueError("Invalid list fields")

        limit = body.get("limit", 50)

        if type(limit) is not int or not 1 <= limit <= 50:
            raise ValueError("Invalid page size")

        after = body.get("after")

        if after is not None:
            if not isinstance(after, str):
                raise ValueError("Invalid cursor")
            after = uuid.UUID(after)

        with pool.connection() as conn:
            rows = conn.execute(
                """
                SELECT fact_id, content, revision
                FROM charlie_mem0_stage.private_facts
                WHERE namespace = %s
                  AND NOT deleted
                  AND (
                    %s::uuid IS NULL
                    OR fact_id > %s::uuid
                  )
                ORDER BY fact_id
                LIMIT %s
                """,
                (owner, after, after, limit + 1)
            ).fetchall()

        has_more = len(rows) > limit
        page = rows[:limit]

        return self.send(200, {
            "ok": True,
            "facts": [
                {
                    "id": str(row[0]),
                    "content": row[1],
                    "revision": row[2]
                }
                for row in page
            ],
            "has_more": has_more,
            "next_after": str(page[-1][0])
                if has_more and page else None
        })

    def _write_private(self, owner, body):
        if set(body) != {
            "action", "fact_id", "content",
            "expected_revision", "operation_id"
        }:
            raise ValueError("Invalid write fields")

        action = body["action"]
        fact_id = body["fact_id"]
        content = body["content"]
        revision = body["expected_revision"]
        operation = body["operation_id"]

        if action not in ("add", "replace", "delete"):
            raise ValueError("Invalid action")

        if not isinstance(fact_id, str):
            raise ValueError("Invalid fact ID")

        fact_id = uuid.UUID(fact_id)

        if type(revision) is not int or revision < 0:
            raise ValueError("Invalid revision")

        if (
            not isinstance(operation, str)
            or not re.fullmatch(r"[A-Za-z0-9_-]{8,128}", operation)
        ):
            raise ValueError("Invalid operation ID")

        if action == "delete":
            if content is not None:
                raise ValueError("Delete content must be null")
        elif (
            not isinstance(content, str)
            or not 1 <= len(content) <= 10000
            or not content.strip()
        ):
            raise ValueError("Invalid fact content")

        with pool.connection() as conn:
            row = conn.execute(
                """
                SELECT fact_id, revision, replay, outcome
                FROM charlie_mem0_stage.apply_private_fact(
                    %s, %s, %s, %s, %s, %s
                )
                """,
                (
                    owner, operation, action,
                    fact_id, content, revision
                )
            ).fetchone()

            if row is None:
                raise RuntimeError("Fact operation returned no row")

            # Store a replay receipt in the same transaction as the
            # authoritative write. Retry recovery is namespace-scoped.
            conn.execute(
                """
                INSERT INTO charlie_mem0_stage.private_fact_operation_receipts
                    (namespace, operation_id, fact_id, revision, outcome)
                VALUES (%s, %s, %s, %s, %s)
                ON CONFLICT (namespace, operation_id) DO NOTHING
                """,
                (owner, operation, row[0], row[1], row[3]),
            )

        return self.send(200, {
            "ok": True,
            "id": str(row[0]),
            "revision": row[1],
            "replay": row[2],
            "outcome": row[3],
            "semantic_sync": "pending"
                if row[3] != "unchanged" else "unchanged"
        })
