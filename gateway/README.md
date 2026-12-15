# Folder `gateway/` — Konfigurasi & Skrip Pembantu Supergateway

Folder ini berisi contoh konfigurasi `supergateway` untuk menggabungkan beberapa server MCP ke satu endpoint `/mcp`, contoh konfigurasi autentikasi, serta skrip bash sederhana (`ctl.sh`) untuk memahami langkah yang biasa dikerjakan oleh manajer proses.

---

## Daftar File

| File | Fungsi |
| :--- | :--- |
| [`servers.json`](./servers.json) | Konfigurasi aktif `supergateway` memakai mode `streamableHttp` + `stateful`, menggabungkan server `filesystem` (`@modelcontextprotocol/server-filesystem`) dan contoh [`host-mcp`](../host-mcp/README.md) di path `/`, dilindungi `apiKeyFile` (`.api-key`). |
| [`servers.oauth.example.json`](./servers.oauth.example.json) | Contoh konfigurasi bila klien (misalnya ChatGPT Custom Connector) membutuhkan login OAuth 2.1 / OIDC (`jwt` + metadata RFC 9728). Diarahkan ke penyedia login eksternal di balik domain tunnel tetap. |
| [`docker-compose.oidc.yml`](./docker-compose.oidc.yml) | Contoh Docker Compose untuk menjalankan **Pocket ID** (penyedia login OIDC ringan) bersama **Cloudflare Named Tunnel** menggunakan domain sendiri. |
| [`ctl.sh`](./ctl.sh) | Skrip bash pembanding untuk menjalankan, menghentikan, memeriksa validitas config, membuat key acak (`0600`), dan menguji koneksi end-to-end. |

---

## Pemakaian Cepat

Jika ingin mencoba langsung dengan skrip di folder ini:

```bash
cd gateway

./ctl.sh keygen          # membuat API key acak 256-bit ke .api-key (mode 0600)
./ctl.sh check           # memvalidasi servers.json dan servers.oauth.example.json
./ctl.sh start --tunnel  # menjalankan supergateway (:8000) + cloudflared tunnel di background
./ctl.sh status          # melihat PID, kesehatan endpoint, dan URL tunnel
./ctl.sh smoke           # menguji penolakan HTTP 401 (tanpa key) dan akses HTTP 200 (dengan Bearer key)
./ctl.sh audit           # melihat catatan pemakaian tool dari contoh host-mcp
./ctl.sh stop            # menghentikan proses dengan bersih
```

Jika ingin menjalankan langsung **tanpa `ctl.sh`**, cukup buat file `.api-key` lalu jalankan 2 perintah seperti biasa:

```bash
openssl rand -hex 32 > .api-key && chmod 600 .api-key
npx -y supergateway --config ./servers.json
# di terminal lain:
cloudflared tunnel --no-autoupdate --url http://127.0.0.1:8000
```

> **Catatan tentang Cloudflare Quick Tunnel (`trycloudflare.com`):**
> Quick Tunnel gratis tanpa akun Cloudflare sangat praktis untuk tes cepat, tetapi dibatasi rate limit (`HTTP 429`) bila dinyalakan-matikan berulang kali dalam jeda rapat, dan alamat URL-nya selalu berubah tiap restart. Untuk pemakaian tetap, gunakan **Named Tunnel** (`cloudflared tunnel run --token ...`).
