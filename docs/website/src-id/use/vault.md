# Menyimpan kunci di vault

Kunci API yang ditempel di konfigurasi MCP tersimpan sebagai teks biasa. Agent mana pun yang
bisa membaca berkas itu bisa membaca kuncinya. Vault menyimpan tiap kunci terenkripsi di
mesin ini, dan baru memberikannya ke sebuah program saat program itu dijalankan.

Vault tidak pernah mencetak kunci. Tidak ada perintah `get` dan tidak ada flag untuk
menampilkannya.

## Tambah, lihat, dan hapus kunci

```sh
contexere vault set gh --note 'Token GitHub untuk server MCP'
contexere vault list
contexere vault list --json
contexere vault rm gh
```

`set` meminta nilainya lewat isian tersembunyi. Di skrip, kirim lewat stdin. Nilai tidak
boleh kosong dan harus di bawah 64 KiB.

Nama kunci terdiri dari 1 sampai 64 karakter dari `a-z`, `0-9`, `.`, `_` dan `-`, dan
diawali huruf atau angka. Nama lain ditolak sebelum ada berkas yang disentuh.

`list` menampilkan nama, catatan, dan kapan tiap kunci terakhir dipakai. Nilainya tidak
ditampilkan. Di mesin yang belum punya vault, hasilnya `No keys in the vault.` dan `--json`
mencetak daftar `keys` yang kosong.

## Menjalankan program dengan kunci

```sh
contexere run --env GITHUB_TOKEN=vault:gh -- gh api user
```

`run` membuka semua kunci yang diminta, lalu menjalankan perintah dengan variabel itu
terpasang. Kunci hanya ada di lingkungan program itu, tidak di tempat lain. Semua yang ada
setelah `--` pertama diteruskan ke perintah apa adanya, termasuk kata seperti `--env`.

`run` gagal dengan aman. Kalau ada kunci yang hilang atau vault tidak bisa dibuka, ia keluar
dengan status 1 dan perintahnya tidak pernah jalan.

## Memindahkan kunci dari konfigurasi MCP

```sh
contexere vault adopt --plan    # tampilkan perubahan, tidak menulis apa pun
contexere vault adopt
```

Tutup semua agent dulu. Host yang masih jalan bisa menulis balik konfigurasi lamanya.

`adopt` memeriksa konfigurasi MCP tiap host yang didukung. Untuk setiap server stdio yang
`env`-nya berisi nilai literal di bawah nama yang mirip kunci, ia:

1. menyimpan nilainya di vault,
2. membacanya kembali untuk dicek,
3. membuat cadangan terenkripsi dari berkas lama,
4. menulis ulang entri agar jalan lewat `contexere run --env NAME=vault:<kunci> --`, dan membuang nilainya dari `env`.

Setiap nilai yang berbeda mendapat satu kunci. Namanya diambil dari nama variabel env, lalu
nama server, lalu nama folder proyek kalau nama sudah terpakai. Nilai yang sudah ada di
vault memakai kunci yang sama. Nilai berbentuk `$NAME` atau `${NAME}` dibiarkan, begitu juga
yang kosong dan entri yang sudah jalan lewat `contexere run`.

Nyalakan ulang agent Anda sesudahnya supaya membaca konfigurasi yang baru.

### Yang dibiarkan untuk Anda

Sebagian kunci tidak aman dipindah oleh program tanpa risiko merusak konfigurasi. `adopt`
membiarkan berkas dan entri ini apa adanya, dan `contexere doctor` menghitungnya sebagai
yang perlu dipindah dengan tangan:

- konfigurasi dengan komentar, seperti pengaturan Zed atau VS Code. Menulis ulangnya akan
  membuang komentar.
- kunci di argumen perintah, misalnya `--token NILAI`.
- header di server jarak jauh. Contexere belum bisa menyuntikkan ke header.

Berkas konfigurasi yang tidak bisa diurai juga dibiarkan. `contexere doctor` tidak bisa
menghitung kunci di dalamnya, jadi ia melaporkan
`mcp keys: unknown, a host config could not be read (<host>)`.

Untuk memindahkannya dengan tangan, jalankan `contexere vault set <nama>`, lalu ubah entri
agar jalan lewat `contexere run --env NAME=vault:<nama> -- <perintah lama> <argumen lama>`
dan hapus nilai literalnya dari berkas.

### Memulihkan cadangan

Setiap adopt yang mengubah berkas menulis berkas lamanya ke
`~/.contexere/backups/<timestamp>/<host>-<berkas>.age`. `<host>` adalah nama host dalam huruf
kecil, dengan setiap karakter di luar `a-z` dan `0-9` diganti `-` (Claude Code menjadi
`claude-code`), dan `<berkas>` adalah nama berkas konfigurasinya sendiri, misalnya
`mcp.json`. Cadangan itu dienkripsi ke identitas vault Anda, karena salinan biasa akan
menjadi kunci di disk lagi.

Contexere tidak punya perintah pemulihan. Untuk memulihkan, buka dengan alat
[`age`](https://github.com/FiloSottile/age) dan identitas vault, lalu tulis hasilnya di atas
konfigurasi. Jalankan di terminal Anda sendiri. Guard menolak agent membaca ini.

Dengan penyimpanan berkas:

```bash
age -d -i ~/.contexere/vault/identity ~/.contexere/backups/<timestamp>/<host>-<berkas>.age > <berkas>
```

Dengan penyimpanan keychain, identitas langsung mengalir dari keychain ke `age` dan tidak
pernah menyentuh disk:

```bash
age -d -i <(security find-generic-password -s contexere-vault -a identity -w) ~/.contexere/backups/<timestamp>/<host>-<berkas>.age > <berkas>
```

## Di mana kunci disimpan

| apa | di mana |
|---|---|
| tiap kunci | `~/.contexere/vault/<nama>.age`, satu berkas terenkripsi age per kunci |
| daftar kunci | `~/.contexere/vault/index.json`, hanya nama dan catatan |
| identitas pembukanya | keychain sistem, layanan `contexere-vault` |
| identitas, tanpa keychain | `~/.contexere/vault/identity`, mode 600 |

Identitas berupa berkas lebih lemah. Apa pun yang jalan sebagai Anda bisa membaca berkas
mode 600, sedangkan keychain bisa bertanya dulu sebelum menyerahkan identitas.
`contexere doctor` memberi tahu yang mana yang Anda pakai:

```
vault: keychain
vault: file (mode 600, weaker: an agent running as you can reach it by a route the guard does not know)
```

Keychain yang ada tapi tidak bisa dibuka, misalnya di mesin Linux yang Anda akses lewat
ssh, membuat `vault set` dan `vault adopt` gagal. Setel `CONTEXERE_VAULT_BACKEND=file`
saat pertama kali menjalankan `vault set` atau `vault adopt`. Identitasnya lalu disimpan
di berkas mode 600, dan semua proses sesudahnya menemukan berkas itu dan memakainya. Ini
hanya berlaku sebelum vault berisi kunci: kunci yang sudah ada dikunci dengan identitas di
keychain, jadi keychain itu tetap harus dibuka.

Ia juga melaporkan kunci yang masih berupa teks biasa:

```
mcp keys: 3 left as plain text in host configs (Claude Code: GITHUB_TOKEN), run contexere vault adopt
mcp keys: 1 needs adopting by hand (Zed Editor: github)
mcp keys: none
```

Identitas yang hilang tidak bisa dipulihkan, dan kunci yang dienkripsi dengannya ikut
hilang. Simpan salinan sendiri untuk kunci yang tidak bisa Anda dapatkan lagi.

### Pertanyaan keychain di macOS

Setelah Contexere diperbarui, macOS bisa bertanya sekali apakah `contexere` boleh memakai
item keychain. Jawab **Always Allow**.

## Yang tidak bisa dilakukan agent

Guard menolak perintah shell dari agent yang membaca folder vault, folder cadangan, atau
identitas, baik lewat `cat`, `cp`, maupun perintah keychain. Guard juga menolak agent yang
memanggil `contexere run`, dari shell maupun dari alat MCP run milik Contexere, karena itu
akan menaruh kunci di proses yang dikendalikan agent dan perintah apa pun bisa mencetaknya.
Entri MCP yang ditulis `adopt` dijalankan oleh host, jadi nilainya tidak pernah sampai ke
agent. Di Claude Code, Write atau Edit ke folder vault juga ditolak, jadi agent tidak bisa
menimpa identitas.

Alat lain, seperti membaca berkas, pencarian, atau mengambil halaman web, tidak ditolak.
Keluaran Read, Grep, dan shell yang dilihat hook akan disamarkan dari identitas age
sebelum agent melihatnya.

`contexere vault list` dan `contexere doctor` tetap boleh. Keduanya tidak mencetak nilai.

Guard bekerja pada perintah yang dikirim agent lewat hook-nya. Skrip yang membuka berkas dari
dalam program lain ada di luar jangkauannya. [Apa yang dilindungi, dan apa yang tidak](../concepts/threat-model.md)
mencantumkan semua batasnya, termasuk host yang tidak menerima penolakan.
