# Sietch blind relay

Run from the workspace root. For local testing, start the relay and a running Sietch daemon on the same machine.

```sh
cargo run -p sietch-relay -- --listen 127.0.0.1:8787
# In another terminal
sietchd remote enable --relay ws://127.0.0.1:8787
sietchd remote status
sietchd pair
```

The relay defaults to `0.0.0.0:8787` (`SIETCH_RELAY_LISTEN`). Set `SIETCH_RELAY_SECRET` or `--auth-secret` to restrict daemon registration. Configure the matching secret in the daemon settings or with `--relay-secret`. Command arguments can appear in shell history and process listings. Clients only need a pairing offer. Defaults are `--max-daemons 1024` and `--max-sessions-per-daemon 32`. Check live registrations with `GET /health`.

## Docker and WSS

Set a strong `SIETCH_RELAY_SECRET` in the deployment environment before running the container.

```sh
docker build -f crates/sietch-relay/Dockerfile -t sietch-relay .
docker run --rm -e SIETCH_RELAY_SECRET -p 127.0.0.1:8787:8787 sietch-relay
```

Example Caddyfile for a public hostname with TLS and WebSocket upgrades.

```caddy
relay.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

Use `wss://relay.example.com` outside local testing. Keep query strings out of proxy logs because daemon session URLs contain single-use tokens. Route all three WebSocket endpoints to the same relay instance. Registrations and pending sessions are in memory.

## Trust boundary

Noise IX message one contains only the daemon ID and public key. The responder returns a handshake challenge. The daemon then sends an encrypted registration including the optional secret. Only after verifying this proof against the fresh handshake does the relay install or replace a slot and return the final encrypted acknowledgement. Control messages use this channel too. WSS authenticates the relay endpoint.

Client and daemon use their existing Noise IK session end to end. The relay copies opaque binary messages up to 65,535 bytes. It sees connection metadata, timing and sizes. Active slots reject different daemon keys, but a disconnected ID has no persistent reservation. The client pins the daemon key from the pairing offer.
