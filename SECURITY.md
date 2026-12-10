# Security

## Supported Versions

Security fixes target the current `main` branch until versioned releases are
published. After `v0.1.0`, supported release lines will be listed here.

## Reporting

Do not open public issues for secrets, payment verification failures, broker
credential handling problems, authentication bypasses, or data exposure.

Send a private report to the repository owner with:

- affected area
- reproduction steps
- expected impact
- logs or screenshots with secrets removed
- suggested fix, if known

## Secrets

Never commit:

- broker API keys or access tokens
- market-data provider tokens
- account identifiers tied to live financial accounts
- database passwords for shared environments

Use `.env` locally and repository secrets in automation.

## Trading Safety

The app must not place broker orders. A broker key, if configured, is used read-only for market
data.
