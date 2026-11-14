
import json
import re
import psycopg

from gateway import identity, namespace, pool
from gateway_crud import CrudHandler

DOC_READ = "/v1/document/read"
DOC_SAVE = "/v1/document/save"

# The memory gateway owns the PostgreSQL connection pool.

def valid_path(path):
    return (
        isinstance(path, str)
        and 1 <= len(path) <= 512
        and re.fullmatch(r"[A-Za-z0-9_./-]+", path) is not None
        and all(
            component not in ("", ".", "..")
            for component in path.split("/")
        )
    )

class DocumentHandler(CrudHandler):
    def do_POST(self):
        if self.path not in (DOC_READ, DOC_SAVE):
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

            if not 1 <= size <= 32768:
                raise ValueError("Invalid request size")

            body = json.loads(self.rfile.read(size))

            if not isinstance(body, dict):
                raise ValueError("Invalid JSON object")

            writing = self.path == DOC_SAVE

            allowed = (
                {"path", "content", "expected_revision", "operation_id"}
                if writing else {"path"}
            )

            if set(body) != allowed:
                raise ValueError("Invalid fields")

            path = body["path"]

            if not valid_path(path):
                raise ValueError("Invalid path")

            owner = namespace(claims, "shared")

            if writing:
                if not claims["shared_write"]:
                    return self.send(
                        403, {"error": "shared write forbidden"}
                    )

                content = body["content"]
                revision = body["expected_revision"]
                operation = body["operation_id"]

                if not isinstance(content, str) or len(content) > 20000:
                    raise ValueError("Invalid content")

                if type(revision) is not int or revision < 0:
                    raise ValueError("Invalid revision")

                if (
                    not isinstance(operation, str)
                    or re.fullmatch(
                        r"[A-Za-z0-9_-]{8,128}", operation
                    ) is None
                ):
                    raise ValueError("Invalid operation ID")

                with pool.connection() as conn:
                    row = conn.execute(
                        """
                        SELECT new_revision, was_replay
                        FROM charlie_mem0_stage.put_shared_document(
                            %s, %s, %s, %s, %s
                        )
                        """,
                        (
                            owner, path, content,
                            revision, operation
                        )
                    ).fetchone()

                if row is None:
                    raise RuntimeError("No document result")

                return self.send(200, {
                    "ok": True,
                    "path": path,
                    "revision": row[0],
                    "replay": row[1],
                    "semantic_sync": "pending"
                })

            with pool.connection() as conn:
                row = conn.execute(
                    """
                    SELECT content, revision
                    FROM charlie_mem0_stage.shared_documents
                    WHERE namespace = %s AND path = %s
                    """,
                    (owner, path)
                ).fetchone()

            if row is None:
                return self.send(
                    404, {"error": "document not found"}
                )

            return self.send(200, {
                "ok": True,
                "path": path,
                "content": row[0],
                "revision": row[1]
            })

        except PermissionError:
            return self.send(
                401, {"error": "unauthorized"}
            )

        except (ValueError, TypeError, KeyError):
            return self.send(
                400, {"error": "invalid request"}
            )

        except psycopg.Error as error:
            if error.sqlstate in ("CD001", "CD002"):
                return self.send(
                    409, {"error": "document conflict"}
                )

            print(
                "DOCUMENT DB ERROR:",
                type(error).__name__,
                "SQLSTATE:",
                error.sqlstate,
                flush=True
            )

            return self.send(
                503, {"error": "document database unavailable"}
            )

        except Exception as error:
            print(
                "DOCUMENT ERROR:",
                type(error).__name__,
                flush=True
            )

            return self.send(
                503, {"error": "document operation unavailable"}
            )

    def log_message(self, format, *args):
        pass
