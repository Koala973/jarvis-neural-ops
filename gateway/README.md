# Jarvis Gateway 部署

客户端选择 Anthropic，地址填网关根地址，密钥只填签发的 `jgv_` 令牌。每人签发一枚。公网入口必须使用 HTTPS，限制 `/admin/*` 来源。额度按 UTC 日统计，按请求完成后的用量结算，最后一笔可能超出剩余额度。同一令牌只允许一笔在途请求。吊销阻止新请求，已转发的请求仍会结算。

| 环境变量 | 设置 |
| --- | --- |
| `JARVIS_UPSTREAM_BASE_URL` | 上游 HTTPS 根地址，可含 `/plan/anthropic`、`/v1` 或 `/v1/messages` |
| `JARVIS_UPSTREAM_API_KEY` | 服务端密钥，使用密文变量 |
| `JARVIS_GATEWAY_ADMIN_KEY` | 独立管理密钥，使用密文变量 |
| `JARVIS_ALLOWED_MODELS` | 默认 `MiniMax-M4,glm-5.4,kimi-k3.1-pro` |
| `JARVIS_GATEWAY_BIND` | Windows 默认 `127.0.0.1:8787` |
| `JARVIS_GATEWAY_DATA_DIR` | Windows 默认 `./jarvis-gateway-data`，仅服务账号可读写 |

## Windows

在仓库根目录执行。首次生成的管理密钥须保存到服务账号的密钥库。服务运行时用管理接口签发，离线 CLI 与服务互斥。

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\cargo.ps1 build -p jarvis-gateway --release --offline
$target = (powershell -ExecutionPolicy Bypass -File .\scripts\cargo.ps1 metadata --format-version 1 --no-deps --offline | ConvertFrom-Json).target_directory
$exe = Join-Path $target 'release\jarvis-gateway.exe'
$env:JARVIS_GATEWAY_ADMIN_KEY = & $exe --generate-admin-key
$env:JARVIS_UPSTREAM_BASE_URL = 'https://your-provider.example/plan/anthropic'
$env:JARVIS_UPSTREAM_API_KEY = Read-Host -MaskInput 'Upstream API key'
$env:JARVIS_GATEWAY_DATA_DIR = 'C:\ProgramData\JarvisGateway'
$issued = & $exe --issue-token pc01 --daily-limit 100000 --rpm 30 --data-dir $env:JARVIS_GATEWAY_DATA_DIR | ConvertFrom-Json
& $exe
```

## Cloudflare Workers

在 `gateway/` 下创建下列 `wrangler.toml`。生产使用单个 [Durable Object](https://developers.cloudflare.com/changelog/post/2026-07-09-restrict-new-kv-backed-namespaces/) 的持久化存储，确保吊销与计量由同一实例处理。

```toml
name = "jarvis-gateway"
main = "cloudflare-worker.js"
compatibility_date = "2025-09-01"

[vars]
JARVIS_UPSTREAM_BASE_URL = "https://your-provider.example/plan/anthropic"

[[durable_objects.bindings]]
name = "GATEWAY"
class_name = "Gateway"

[[migrations]]
tag = "v1"
new_sqlite_classes = ["Gateway"]
```

```sh
npx wrangler login
npx wrangler deploy
npx wrangler secret put JARVIS_UPSTREAM_API_KEY
npx wrangler secret put JARVIS_GATEWAY_ADMIN_KEY
```

## EdgeOne Pages 或普通 KV

在 [EdgeOne Pages](https://pages.edgeone.ai/document/edge-functions) 项目中把脚本复制到 `edge-functions/[[default]].js`，将最后一行换为 `export default onRequest`。配置上表前三项并绑定 `JARVIS_KV` 命名空间，发布项目。Cloudflare 普通 KV 模式去掉 Durable Object 绑定及迁移，改用 `JARVIS_KV` 绑定。

仅限低频单写测试。[普通 KV](https://developers.cloudflare.com/kv/concepts/how-kv-works/) 跨节点存在同步延迟，整表并发写可能丢失更新，无法保证秒级吊销或精确并发额度。需要强一致时使用 Windows 服务或上述 Durable Object。

## 在线签发与吊销

以下命令使用 PowerShell 7。在管理端读取 `$issued.token`，仅签发时返回一次。吊销命令在需要时单独执行。

```powershell
$base = 'http://127.0.0.1:8787'
$admin = @{'X-Admin-Key'=$env:JARVIS_GATEWAY_ADMIN_KEY}
Invoke-RestMethod "$base/health"
$body = @{label='pc02'; daily_token_limit=100000; rpm_limit=30; expires_in_hours=720; allowed_models=@('MiniMax-M4')} | ConvertTo-Json
$issued = Invoke-RestMethod "$base/admin/tokens" -Method Post -Headers $admin -ContentType application/json -Body $body
Invoke-RestMethod "$base/admin/tokens" -Headers $admin
Invoke-RestMethod "$base/admin/audit" -Headers $admin
```

```powershell
Invoke-RestMethod "$base/admin/tokens/revoke" -Method Post -Headers $admin -ContentType application/json -Body (@{id=$issued.id} | ConvertTo-Json)
```