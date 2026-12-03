# Charlie

![Charlie](apps/web/public/charlie-brand-assets/charlie-mascot-source.png)

Charlie is a self-hosted intelligence system derived from [Rakazo](https://github.com/elie222/rakazo), with its own web identity and owner-controlled deployment.

## Status
Stage 1: server foundation based on Rakazo v0.18.0. Upstream bot, model, tool and sandbox features are retained. Hybrid memory and native Charlie Buddy integration are subsequent stages, not released here.

## Deployment
Review [upstream self-hosting](docs/self-host.md) and [production configuration](docs/self-host-production.md). Configure a private .env using infra/compose/charlie.env.example, and configure host Caddy for the loopback web service. Run scripts/deploy-charlie-server.sh from a clean main checkout. For updates see [UPDATES.md](docs/UPDATES.md).

Upstream release proposals never deploy automatically. Only the owner authorizes a production deployment.

## License
Apache-2.0. Upstream copyright and notices are retained in LICENSE and NOTICE. See [UPSTREAM.md](UPSTREAM.md).
