# Menjalankan Supergateway + Cloudflare Tunnel Secara Mandiri

Branch ini berdiri sendiri (terpisah penuh dari kode Rust di `main`) sebagai rujukan dan bahan belajar tentang cara paling sederhana menghubungkan server MCP lokal ke klien AI online (`gemini.google.com`, `chatgpt.com`, Claude, Cursor, dan sejenisnya) menggunakan **Supergateway** dan **Cloudflare Tunnel** murni — sekaligus menjelaskan apa saja yang dikerjakan `span` di balik layar.

> **Catatan:** "sederhana" di sini adalah definisi yang opinionated, yaitu sederhana menurut sudut pandang teknis: hanya dua komponen (Supergateway dan Cloudflare Tunnel) dan tanpa lapisan tambahan. Bagi kebanyakan orang, terutama yang awam, ini tidak sederhana. Terminal, Node/Bun, API key, proses background, dan URL tunnel yang berubah-ubah harus diurus sendiri. Anggap dokumen ini bahan belajar, bukan panduan praktis untuk semua orang.

---

## Cara Paling Cepat di Terminal (Tanpa `span`, Tanpa Skrip Tambahan)

Di Linux, macOS, maupun Windows/WSL yang sudah terpasang `node` (atau `bun`) dan `cloudflared`, Anda cukup membuka **2 terminal**:

```bash
# Terminal 1 — Angkat MCP server lokal ke HTTP lokal dengan proteksi API key
export MCP_KEY="$(openssl rand -hex 32)"
echo "API Key: $MCP_KEY"

npx -y supergateway \
  --stdio "npx -y @modelcontextprotocol/server-filesystem ." \
  --outputTransport streamableHttp \
  --stateful \
  --host 127.0.0.1 \
  --port 8000 \
  --healthEndpoint /healthz \
  --apiKey "$MCP_KEY"
```

```bash
# Terminal 2 — Buka alamat HTTPS publik menuju 127.0.0.1:8000
cloudflared tunnel --no-autoupdate --url http://127.0.0.1:8000
```

- Jika memakai Bun, ganti `npx -y supergateway` menjadi `bunx supergateway`.
- Alamat endpoint yang dipakai oleh klien MCP ada di **`https://<subdomain>.trycloudflare.com/mcp`**.
- **Kenapa `--outputTransport streamableHttp --stateful`?** Jalur lama `GET /sse` sering tertahan buffer di tunnel ketika mengirim frame awal `event: endpoint`, sedangkan **`POST /mcp` (Streamable HTTP)** langsung merespons tanpa delay.

---

## Bagaimana Cara Kerjanya?

Sebenarnya ada **3 bagian terpisah** yang bekerja bersama:

1. **Cloudflare Tunnel (`cloudflared`)**  
   Membuka jalur HTTPS aman dari internet menuju `127.0.0.1:8000` di mesin Anda tanpa perlu membuka port firewall atau memiliki IP publik.
2. **Transport Gateway (`supergateway`)**  
   Hanya bertugas menerima HTTP request dari luar, mengecek izin akses (API key atau token OAuth/JWT), lalu menerjemahkannya ke proses MCP `stdio` di lokal (dan bisa menggabungkan beberapa MCP sekaligus ke 1 URL). **`supergateway` sendiri tidak punya kemampuan baca file atau eksekusi terminal.**
3. **Server MCP itu sendiri**  
   Bagian inilah yang menyediakan kemampuan nyata (akses file, terminal, git, browser, database, dan sebagainya). Di branch ini, [`host-mcp/`](./host-mcp/README.md) hanya contoh kecil; untuk pemakaian harian yang lengkap, sangat disarankan memakai server MCP komunitas yang mapan dan dirawat aktif sesuai kebutuhan Anda.

---

## Apa Sebenarnya Peran `span`?

Kalau di terminal cukup dua perintah di atas, lalu untuk apa `span` dibuat?

`span` pada dasarnya mengemas alur manual tersebut menjadi aplikasi desktop & CLI bawaan OS (Windows, macOS, Linux) agar orang yang tidak ingin repot mengurus terminal tetap bisa memakainya dengan mudah:
- Menyediakan runtime (`node`, `supergateway`, `cloudflared`) tanpa instalasi terpisah.
- Memeriksa kesiapan port, file konfigurasi, dan binary sebelum berjalan.
- Mengelola start, stop, status, log, serta antarmuka desktop di satu tempat.
- Menyediakan opsi auth dan manajemen tunnel tanpa membungkus ulang protokol `supergateway`.

---

## Isi Branch Ini

| Folder / File | Penjelasan |
| :--- | :--- |
| [`gateway/`](./gateway/README.md) | Contoh konfigurasi gabungan beberapa MCP server (`servers.json`), template login OAuth/OIDC, dan skrip bash (`ctl.sh`) yang memperlihatkan alur start/stop/cek secara langsung. |
| [`host-mcp/`](./host-mcp/README.md) | Contoh kecil MCP server berbasis Bun untuk sekadar ilustrasi (beserta daftar rekomendasi MCP komunitas yang jauh lebih lengkap untuk dipakai di dunia nyata). |

---

## Catatan Penting Saat Menghubungkan ke Klien AI

- **`gemini.google.com`, Claude, Cursor, Codex, OpenCode, `curl`:** mendukung autentikasi **API Key / Bearer Token** (`Authorization: Bearer <key>`). Mode ini didukung langsung oleh `supergateway` melalui `--apiKey` atau `apiKeyFile` di `servers.json`.
- **`chatgpt.com` (Custom MCP Connector):** umumnya hanya memberi pilihan **No authentication** atau **OAuth**. Karena `supergateway` bertindak sebagai *Resource Server* (hanya memverifikasi token JWT, bukan menerbitkan login OAuth), untuk login penuh dari ChatGPT diperlukan penyedia login eksternal (misalnya Pocket ID) di balik domain tunnel tetap — lihat contohnya di [`gateway/`](./gateway/README.md).
