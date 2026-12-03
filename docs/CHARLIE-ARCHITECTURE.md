# Charlie architecture
Stage 1 runs the upstream API, worker, web, PostgreSQL and Docker sandbox supervisor on Ubuntu, behind host Caddy. The same HTTPS hostname is used over LAN and Tailscale on the owner's network. The web identity is Charlie; upstream internal IDs are preserved.
Stage 2 is planned: Honcho and Hindsight integration, Nomic embeddings, memory provenance, revisions and deletion. Stage 3 is planned: existing native Windows Charlie Buddy with local inference and authenticated Chief integration. Neither is implemented by this stage.
