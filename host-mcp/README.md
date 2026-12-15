# Folder `host-mcp/` — Sekadar Contoh Minimal (Bukan Standar Produksi)

Folder ini **hanyalah contoh kecil** MCP server berbasis `stdio` (menggunakan TypeScript + Bun) untuk memperlihatkan bagaimana cara kerja server MCP host di balik `supergateway` (termasuk pengaturan level akses, pembatasan folder kerja, dan catatan log pemakaian tool).

> **Penting:** Untuk keperluan kerja nyata, **jangan terpaku pada contoh ini.** Pengguna sangat disarankan memakai server MCP resmi atau proyek komunitas yang jauh lebih matang, fiturnya lebih lengkap, teruji di berbagai OS, dan punya komunitas yang aktif sesuai kebutuhan spesifik masing-masing.

---

## Rekomendasi MCP Server Komunitas (Sesuai Kebutuhan)

| Kebutuhan / Skenario | Contoh MCP yang Lebih Matang & Aktif | Kenapa Dipilih |
| :--- | :--- | :--- |
| **Akses File Terbatas** | [`@modelcontextprotocol/server-filesystem`](https://github.com/modelcontextprotocol/servers/tree/main/src/filesystem) | Server referensi resmi MCP; jelas izin baca/tulis per direktori. |
| **Kontrol Terminal, File & Aplikasi Host** | [DesktopCommanderMCP (`@wonderwhy-er/desktop-commander`)](https://github.com/wonderwhy-er/DesktopCommanderMCP) | Mendukung eksekusi terminal interaktif, edit file presisi, pencarian kode, dan lintas Windows/macOS/Linux. |
| **Otomasi Browser** | [Playwright MCP (`@playwright/mcp`)](https://github.com/microsoft/playwright-mcp) | Dikelola langsung oleh Microsoft untuk navigasi dan otomasi browser yang stabil. |
| **Git & Repositori** | [`mcp-server-git`](https://github.com/modelcontextprotocol/servers/tree/main/src/git) atau [GitHub MCP Server](https://github.com/github/github-mcp-server) | Lebih aman dan terstruktur untuk operasi repo, diff, commit, issue, dan PR dibanding shell mentah. |
| **Database, Container, Layanan Lain** | Postgres / SQLite / Docker / Kubernetes MCP | Gunakan MCP spesifik sesuai domain kerja agar permission dan parameter tool jauh lebih rapi dan aman. |

Cukup daftarkan server pilihan Anda ke [`../gateway/servers.json`](../gateway/servers.json) atau langsung lewat flag `--stdio` milik `supergateway`.

---

## Ringkasan Isi Contoh `host-mcp/`

Jika ingin melihat bagaimana contoh server sederhana ini disusun:

- `src/index.ts` — entry point transport `stdio`.
- `src/server.ts` — contoh registrasi tool (`system_info`, `harness_status`, `read_file`, `list_dir`, `tmux_list`, `tmux_capture`, serta opsional `write_file` dan `exec`).
- `src/policy.ts` — contoh pengaturan profil `HOST_MCP_PROFILE` (`readonly`, `workspace`, `admin`) dan pengecekan agar akses path tidak keluar dari `HOST_MCP_WORKSPACE_ROOTS`.
- `src/audit.ts` — contoh penulisan log JSONL (`HOST_MCP_AUDIT_LOG`).
- `test/policy.test.ts` — unit test dasar.

### Menjalankan Unit Test Contoh Ini

```bash
cd host-mcp
bun install
bun test
```
