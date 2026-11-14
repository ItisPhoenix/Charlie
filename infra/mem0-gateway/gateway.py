"""Authenticated, model-free Mem0-compatible memory gateway.

Charlie uses its configured Main Model to decide what to remember and how to
interpret recalled candidates. The gateway only stores facts and performs
bounded lexical retrieval. It never initializes an LLM or an embedding model.

The gateway requires the additive SQL schema in schema_lexical.sql.
"""
import base64
import binascii
import hashlib
import hmac
import json
import os
import re
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from psycopg_pool import ConnectionPool

secret = bytes.fromhex(os.environ["MEM0_GATEWAY_SECRET"])
if len(secret) < 32:
    raise RuntimeError("Mem0 signing secret is too short")

DB_DSN = (
    "postgresql://mem0stage:"
    + os.environ["MEM0_STAGE_DB_PASSWORD"]
    + "@db:5432/mem0stage"
)
pool = ConnectionPool(
    conninfo=DB_DSN, min_size=1, max_size=3,
    kwargs={"autocommit": False}, open=True,
)
valid_id = re.compile(r"^[A-Za-z0-9_-]{1,128}$")
valid_memory_id = re.compile(r"^[0-9a-fA-F-]{36}$")


def b64decode(value):
    return base64.urlsafe_b64decode(value + "=" * ((-len(value)) % 4))


def identity(authorization):
    if not authorization.startswith("Bearer "):
        raise PermissionError("missing token")
    try:
        head, payload, signature = authorization[7:].split(".")
        header = json.loads(b64decode(head))
        claims = json.loads(b64decode(payload))
        actual = b64decode(signature)
        wanted = hmac.new(
            secret, (head + "." + payload).encode(), hashlib.sha256
        ).digest()
        if header != {"alg": "HS256", "typ": "JWT"} or not hmac.compare_digest(actual, wanted):
            raise ValueError("bad signature")
        now = time.time()
        if (
            claims.get("iss") != "charlie-runtime"
            or claims.get("aud") != "charlie-mem0"
            or type(claims.get("iat")) is not int
            or type(claims.get("exp")) is not int
            or claims["iat"] > now + 30
            or claims["exp"] < now
            or claims["exp"] > now + 600
            or claims["exp"] <= claims["iat"]
            or not isinstance(claims.get("bid"), str)
            or not valid_id.fullmatch(claims["bid"])
            or not isinstance(claims.get("sid"), str)
            or not valid_id.fullmatch(claims["sid"])
            or type(claims.get("shared_read")) is not bool
            or type(claims.get("shared_write")) is not bool
        ):
            raise ValueError("invalid claims")
        return claims
    except (ValueError, KeyError, TypeError, UnicodeError,
            OverflowError, binascii.Error) as error:
        raise PermissionError("invalid token") from error


def namespace(claims, scope):
    if scope not in ("private", "shared"):
        raise ValueError("bad scope")
    if scope == "shared" and not claims["shared_read"]:
        raise PermissionError("shared read denied")
    key = (
        claims["sid"] if scope == "shared"
        else claims["sid"] + "\x00" + claims["bid"]
    )
    prefix = "sh_" if scope == "shared" else "pr_"
    return prefix + hashlib.sha256(key.encode()).hexdigest()


def entries(rows):
    output = []
    seen = set()
    for mid, content, rank, source in rows:
        if mid in seen:
            continue
        seen.add(mid)
        output.append({
            "id": str(mid),
            "memory": content,
            "score": float(rank),
            "provenance": "mem0",
            "source": source,
        })
    return output


def candidates(conn, owner, query, limit=8):
    # First pass is indexed full-text/substring recall, second pass offers
    # bounded recent context if phrasing differs. The Main Model judges
    # relevance; this service performs no inference or embedding.
    query = query.strip()
    with conn.cursor() as cur:
        cur.execute(
            """
            WITH corpus AS (
                SELECT id::text AS id, content, created_at,
                       'note'::text AS source
                FROM charlie_mem0_stage.semantic_notes
                WHERE namespace = %s
                UNION ALL
                SELECT fact_id::text, content, NULL::timestamptz AS created_at, 'fact'::text
                FROM charlie_mem0_stage.private_facts
                WHERE namespace = %s AND NOT deleted
                UNION ALL
                SELECT md5(namespace || ':' || path)::text AS id,
                       ('[' || path || '] ' || content)::text AS content,
                       NULL::timestamptz AS created_at, 'document'::text
                FROM charlie_mem0_stage.shared_documents
                WHERE namespace = %s
            ), ranked AS (
                SELECT id, content, source, created_at,
                    ts_rank_cd(
                        to_tsvector('simple', content),
                        websearch_to_tsquery('simple', %s)
                    ) AS relevance,
                    CASE WHEN position(lower(%s) in lower(content)) > 0
                         THEN 1 ELSE 0 END AS exact_match
                FROM corpus
            )
            SELECT id, content,
                   LEAST(1.0, relevance + exact_match * 0.7)::float8,
                   source
            FROM ranked
            WHERE relevance > 0 OR exact_match > 0
            ORDER BY exact_match DESC, relevance DESC,
                     created_at DESC, id
            LIMIT %s
            """,
            (owner, owner, owner, query, query, limit),
        )
        rows = cur.fetchall()
        if len(rows) >= limit:
            return entries(rows)
        # A bounded fallback permits the Main Model to recognize paraphrases.
        # Never return unrelated cross-namespace data.
        cur.execute(
            """
            SELECT id, content, 0.0::float8, source
            FROM (
                SELECT id::text, content, created_at, 'note'::text AS source
                FROM charlie_mem0_stage.semantic_notes WHERE namespace = %s
                UNION ALL
                SELECT fact_id::text, content, NULL::timestamptz AS created_at, 'fact'::text
                FROM charlie_mem0_stage.private_facts
                WHERE namespace = %s AND NOT deleted
                UNION ALL
                SELECT md5(namespace || ':' || path)::text,
                       ('[' || path || '] ' || content)::text,
                       NULL::timestamptz AS created_at, 'document'::text
                FROM charlie_mem0_stage.shared_documents WHERE namespace = %s
            ) AS recent
            ORDER BY created_at DESC, id
            LIMIT %s
            """,
            (owner, owner, owner, limit),
        )
        fallback = cur.fetchall()
    return entries([*rows, *fallback])[:limit]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def send(self, status, value):
        body = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path != "/health":
            return self.send(404, {"error": "not found"})
        try:
            with pool.connection() as conn:
                conn.execute("SELECT 1 FROM charlie_mem0_stage.semantic_notes LIMIT 0")
            return self.send(200, {"ok": True, "mode": "main-model"})
        except Exception:
            return self.send(503, {"ok": False})

    def authenticated_body(self, max_size=16384):
        claims = identity(self.headers.get("Authorization", ""))
        content_type = self.headers.get("Content-Type", "").split(";")[0].strip()
        if content_type != "application/json":
            raise ValueError("JSON required")
        size = int(self.headers.get("Content-Length", "0"))
        if not 1 <= size <= max_size:
            raise ValueError("Invalid payload size")
        body = json.loads(self.rfile.read(size))
        if not isinstance(body, dict):
            raise ValueError("JSON object required")
        return claims, body

    def do_POST(self):
        if self.path not in (
            "/v1/memory/save", "/v1/memory/recall"
        ):
            return self.send(404, {"error": "not found"})
        try:
            claims, request = self.authenticated_body()
            if set(request) - {"scope", "content", "query"}:
                raise ValueError("unknown request fields")
            scope = request.get("scope", "private")
            owner = namespace(claims, scope)

            if self.path.endswith("/save"):
                if scope == "shared":
                    # Shared documents use separate audited owner-grant flow.
                    return self.send(403, {"error": "use authorized shared document flow"})
                content = request.get("content")
                if not isinstance(content, str) or not 1 <= len(content.strip()) <= 10000:
                    raise ValueError("invalid memory content")
                content = content.strip()
                digest = hashlib.sha256(content.encode()).hexdigest()
                with pool.connection() as conn:
                    row = conn.execute(
                        """
                        INSERT INTO charlie_mem0_stage.semantic_notes
                            (id, namespace, content, content_hash)
                        VALUES (%s, %s, %s, %s)
                        ON CONFLICT (namespace, content_hash)
                        DO UPDATE SET updated_at = now()
                        RETURNING id
                        """,
                        (uuid.uuid4(), owner, content, digest),
                    ).fetchone()
                return self.send(200, {"ok": True, "stored": str(row[0])})

            query = request.get("query")
            if not isinstance(query, str) or not 1 <= len(query.strip()) <= 3000:
                raise ValueError("invalid query")
            with pool.connection() as conn:
                records = candidates(conn, owner, query)
            return self.send(200, {"ok": True, "results": records})
        except PermissionError:
            return self.send(401, {"error": "unauthorized"})
        except (ValueError, TypeError, KeyError):
            return self.send(400, {"error": "invalid request"})
        except Exception as error:
            print("MEMORY ERROR:", type(error).__name__, flush=True)
            return self.send(503, {"error": "memory backend unavailable"})


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", 18744), Handler).serve_forever()
