from http.server import ThreadingHTTPServer
from gateway_private_facts import PrivateFactsHandler

server = ThreadingHTTPServer(
    ("0.0.0.0", 18744), PrivateFactsHandler
)
server.daemon_threads = True

print("PRIVATE FACT GATEWAY READY", flush=True)
server.serve_forever(poll_interval=0.5)
