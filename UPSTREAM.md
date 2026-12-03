# Upstream

Charlie is a modified distribution of https://github.com/elie222/rakazo (base v0.18.0). Preserve upstream attribution, security controls and internal protocol identifiers. Charlie-specific changes are versioned separately. Upstream changes are reviewed as pull requests, never applied directly to production. Upstream workflows are not activated in this repository; their original versions remain in upstream history.

On Ubuntu, a local systemd timer detects and prepares stable releases without GitHub Actions. Every update, including bot-requested code changes, requires explicit owner approval and a green validation report before the owner starts the apply service. No stage auto-deploys.
