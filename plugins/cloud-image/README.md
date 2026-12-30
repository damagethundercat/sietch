# Cloud Image

Generates and edits images through the Google Gemini API and OpenAI-compatible image APIs. Build with `cargo build --release` in this directory, then install the directory through Sietch.

## Configuration

| Setting | Purpose |
| --- | --- |
| `googleApiKey`, `openaiApiKey` | Provider keys. Leave blank to use the keys saved in Sietch. A provider's generators are available only when it has a key. |
| `googleBaseUrl`, `openaiBaseUrl` | API hosts. Blank uses the official endpoints. |
| `extraGoogleModels`, `extraOpenaiModels` | Additional model IDs separated by commas or newlines. |

Built-in generators are `gemini-nano-banana-3`, `gpt-image-2.6-flare` and `gpt-image-2.6-sunburst`. All generators are marked `cloud`: prompts and references leave this machine.

Keys are never included in discovery, diagnostics, errors or logs. Failed requests report the HTTP status only, because provider error bodies can quote the key.

## Custom endpoints

Set `openaiBaseUrl` to the server root, with or without a trailing `/v1`. The server must implement:

- `POST /v1/images/generations` with JSON `model`, `prompt` and `size`
- `POST /v1/images/edits` with multipart `model`, `size`, `prompt` and `image[]`, for requests with references

Responses must contain base64 data in `data[0].b64_json`. Image URLs are not downloaded and redirects are not followed.

The key is sent to whichever host is configured. **Set a dedicated `openaiApiKey` when using a third-party host**, otherwise the key saved in Sietch may be sent there. Servers without authentication still need a placeholder key. Make it long and unique, such as `local-placeholder-key-0001`, because Sietch rejects any plugin response that contains the key text. Use HTTPS for anything other than a local server.

## Extra model IDs

IDs may contain letters, digits, `.`, `_`, `-` and `/`. Invalid and duplicate entries are ignored. Sietch does not allow `/` in generator IDs, so `vendor/model` appears as `cloud-image:vendor~model`. The provider still receives `vendor/model`.

## Generation

- `aspectRatio`: `auto` (default) or `W:H`
- `imageSize`: `1K` (default), `2K` or `4K`. OpenAI receives this as the long edge in pixels, rounded to 16. With an `auto` ratio it receives `auto`.
- Up to 8 image or mask references (PNG, JPEG, WebP or GIF, 16 MiB each). Prompts can refer to them as `@1`, `@2` and so on. Masks are sent as ordinary reference images.

Requests time out after 300 seconds. Cancelling closes the connection, but the provider may still bill the request.

Run `cargo test` for unit tests and loopback HTTP tests. No API key is needed.
