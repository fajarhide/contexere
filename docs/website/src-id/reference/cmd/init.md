# `contexere init`

Memasang Contexere ke sebuah agent: menulis konfigurasi hook di tempat host itu
membacanya, dan mendaftarkan server MCP.

```sh
contexere init              # menu interaktif, atau host saat ini kalau tidak ada terminal
contexere init --claude
contexere init --all
contexere init --claude --plan   # tampilkan apa yang akan berubah, tanpa menulis
```

Idempoten. Menjalankannya lagi setelah upgrade adalah langkah yang benar, bukan
risiko.

## Tanpa flag

Di terminal, sebuah menu. Tanpa terminal, yang memang begitulah agent
menjalankannya, menunya tidak bisa digambar, jadi `contexere init` menyetel host
tempat ia berjalan lalu mencetak host mana itu. Host yang tidak bisa ia sebut
dari lingkungannya, termasuk shell biasa, mendapat galat berisi daftar flag,
bukan tebakan: memasang ke host yang tidak diminta siapa pun adalah yang lebih
buruk dari dua kegagalan itu.

## Host

Satu flag per host. Masing-masing menulis format konfigurasi milik host itu di
lokasi milik host itu.

| flag | host |
|---|---|
| `--claude` | Claude Code (Anthropic) |
| `--cursor` | Cursor |
| `--zed` | Zed |
| `--cline` | Cline |
| `--roo`, `--roo-code` | Roo Code |
| `--copilot` | GitHub Copilot CLI |
| `--gemini` | Gemini CLI |
| `--opencode` | OpenCode |
| `--codex` | Codex CLI |
| `--openclaw` | OpenClaw |
| `--antigravity` | Antigravity IDE, dan webhook generik |
| `--hermes` | Hermes Agent |
| `--vscode` | VS Code (MCP) |
| `--pi` | Pi Agent |

Apa yang sebenarnya diizinkan masing-masing host untuk dilakukan Contexere berbeda
jauh. Lihat [Agent yang didukung](../agents.md) sebelum menganggap sebuah flag
otomatis membeli penyulingan shell.

## Mode

| flag | efeknya |
|---|---|
| `--all` | Semua host di atas. Juga menulis `.vscode/mcp.json` di direktori saat ini. |
| `--hook` | Hook saja, tanpa pendaftaran MCP |
| `--mcp` | Pendaftaran MCP saja, tanpa hook |
| `--status` | Laporkan apa yang saat ini terpasang, tanpa mengubah apa pun |
| `--uninstall` | Cabut hook dan server MCP milik Contexere |
| `--plan` | Cetak, per host, setiap berkas yang akan berubah beserta diff-nya, tanpa menulis apa pun (exit 0). Nilai di bawah `env`, `headers`, `environment`, dan nilai kunci bernama kredensial disamarkan. Tidak bisa digabung dengan `--status` atau `--uninstall`. |
| `--help`, `-h` | Bantuan |

## Setelah menjalankannya

```sh
contexere doctor
```

Selalu. `init` melaporkan apa yang ia tulis; `doctor` melaporkan apakah host-nya
membacanya.

**Codex CLI butuh satu langkah lagi.** Ia hanya menjalankan hook yang sudah
dinyatakan tepercaya dan melewati sisanya tanpa sepatah kata. Jalankan `codex`
sekali lalu setujui di bagian "Hooks need review". `contexere doctor` gagal sampai
Anda melakukannya.

## Cadangan

Sebelum `init` mengganti berkas konfigurasi host yang sudah ada, berkas itu disalin ke
`<berkas>.bak`. Hanya salinan pertama yang disimpan, jadi cadangan berisi aslinya dan
bukan suntingan Contexere sebelumnya. Jalankan `--plan` dulu untuk melihat berkas mana
yang tercakup.

`contexere reset` (dan `init --uninstall` untuk Claude Code) mengembalikan cadangan apa adanya lalu menghapusnya, selama berkas itu masih persis hasil install Contexere dari cadangan tersebut. Kalau kamu mengubah berkasnya setelah install, uninstall biasa yang jalan dan cadangan tetap ada.

## Catatan

`--all` satu-satunya flag yang menulis ke direktori saat ini. Selebihnya hanya
menyentuh konfigurasi di direktori home Anda.

Flag host yang tidak dikenali tidak selalu gagal dengan berisik: flag yang salah
ketik pernah menjalankan mode interaktif bawaan lalu keluar dengan status 0
sementara tidak memasang apa pun yang diminta. Baca apa yang ia cetak.

`init` keluar dengan status 1 bila host yang diminta gagal terpasang, setelah mencoba
host lainnya. `--all` melewati Pi bila binary-nya tidak ada di `PATH` Anda, bukan gagal.
