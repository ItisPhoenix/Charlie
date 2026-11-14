"""Namespace-checked semantic note updates/deletes; no model calls."""
import json
import re
import uuid

from gateway import Handler, identity, namespace, pool

VALID_UUID = re.compile(r"^[0-9a-fA-F-]{36}$")


class CrudHandler(Handler):
    def do_POST(self):
        if self.path not in ("/v1/memory/update", "/v1/memory/delete"):
            return super().do_POST()

        try:
            claims, body = self.authenticated_body()
            updating = self.path.endswith("/update")
            required = (
                {"id", "scope", "content"} if updating else {"id", "scope"}
            )
            if set(body) != required:
                raise ValueError("invalid fields")
            memory_id = body["id"]
            if not isinstance(memory_id, str) or not VALID_UUID.fullmatch(memory_id):
                raise ValueError("invalid memory id")
            memory_id = uuid.UUID(memory_id)

            scope = body["scope"]
            owner = namespace(claims, scope)
            if scope == "shared":
                # Shared documents must use the independently gated path.
                return self.send(403, {"error": "shared write forbidden"})

            if updating:
                content = body["content"]
                if not isinstance(content, str) or not 1 <= len(content.strip()) <= 10000:
                    raise ValueError("invalid content")
                content = content.strip()
                digest = __import__("hashlib").sha256(content.encode()).hexdigest()

            with pool.connection() as conn:
                if updating:
                    row = conn.execute(
                        """
                        UPDATE charlie_mem0_stage.semantic_notes
                        SET content = %s, content_hash = %s, updated_at = now()
                        WHERE id = %s AND namespace = %s
                        RETURNING id
                        """,
                        (content, digest, memory_id, owner),
                    ).fetchone()
                else:
                    row = conn.execute(
                        """
                        DELETE FROM charlie_mem0_stage.semantic_notes
                        WHERE id = %s AND namespace = %s
                        RETURNING id
                        """,
                        (memory_id, owner),
                    ).fetchone()
            if row is None:
                return self.send(404, {"error": "memory not found"})
            return self.send(200, {
                "ok": True, "id": str(row[0]),
                "updated": updating, "deleted": not updating,
            })
        except PermissionError:
            return self.send(401, {"error": "unauthorized"})
        except (ValueError, TypeError, KeyError):
            return self.send(400, {"error": "invalid request"})
        except Exception as error:
            print("CRUD ERROR:", type(error).__name__, flush=True)
            return self.send(503, {"error": "memory backend unavailable"})
