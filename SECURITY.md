# Security

BetterRGB's daemon listens only on 127.0.0.1. Every API request needs a random token that is
regenerated each run and written to `daemon.json` in your per-user config folder (owner-only
permissions on Linux). Presets are Luau scripts run in a sandbox without file, network or process access.

If you find a way around either of these, or any other security problem, please report it
privately through GitHub's "Report a vulnerability" button on the repository's Security tab
rather than in a public issue.
