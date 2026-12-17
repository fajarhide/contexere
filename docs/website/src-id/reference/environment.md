# Variabel lingkungan

Semua variabel `CONTEXERE_*` yang dibaca binary-nya. Dikelompokkan menurut alasan Anda
akan meraihnya.

## Yang benar-benar akan Anda pakai

| variabel | efeknya |
|---|---|
| `CONTEXERE_PASSTHROUGH=1` | Lewati pipeline sepenuhnya. Keluaran mentah, setiap kali. |
| `CONTEXERE_SECRET_SOURCES=~/.portal-key:conf/prod.ini` | Sumber kredensial tambahan, dipisah titik dua dan dicocokkan sebagai akhiran path. Mencetaknya ditolak seperti `.env`. |
| `CONTEXERE_DEV_ENV=/work/app/.env.local:/work/*/.env.development` | File `.env` yang kamu tandai khusus dev, dipisah titik dua (titik koma di Windows); `~/` dan `*` (satu segmen path) boleh. Mencetaknya diizinkan kalau file ada di dalam git work tree, tidak pernah langsung di folder home, dan key live di dalamnya tetap disamarkan. Symlink dinilai dari tujuannya, file seukuran batas host 30.000 byte tetap ditolak, begitu juga perintah yang pindah folder atau jalan lewat `ssh` atau `exec`. `doctor` menampilkan daftarnya. |

Ini hal pertama yang harus diraih ketika Anda curiga Contexere mengubah sesuatu yang
seharusnya tidak ia ubah, dan hal yang perlu disetel ketika Anda butuh byte yang
persis dari berkas yang dibaca lewat shell Anda. Keluaran yang identik dengan dan
tanpa variabel itu berarti Contexere tidak terlibat.

## Di mana segala sesuatu tinggal

| variabel | efeknya |
|---|---|
| `CONTEXERE_HOME` | Menaruh seluruh pohonnya, konfigurasi dan data, di satu direktori |
| `CONTEXERE_CONFIG_HOME` | Direktori konfigurasi, kalau Anda mau ia terpisah dari data |
| `CONTEXERE_DATA_HOME` | Direktori data, begitu juga |
| `CONTEXERE_DB_PATH` | Jalur ke basis data SQLite |
| `CONTEXERE_TRANSCRIPT_DIR` | Tempat transkrip sesi ditulis |
| `CONTEXERE_VAULT_BACKEND=file` | Menyimpan identitas vault di berkas mode 600, bukan di keychain sistem. Pakai ini kalau keychain tidak bisa dibuka, misalnya lewat ssh. Setel sebelum vault berisi kunci. Cukup sekali: proses yang menemukan berkas itu akan memakainya. |

`CONTEXERE_DB_PATH` pantas mendapat catatan sendiri. Arahkan ia ke berkas coretan
setiap kali Anda menyelidiki perilaku Contexere dengan tangan:

```sh
CONTEXERE_DB_PATH=/tmp/probe.db contexere exec <perintah>
```

Keluarannya tidak deterministik terhadap basis data yang hangat, karena riwayat
sesi memberi masukan ke penilainya, dan basis data bersama yang hangat membuat
penulisan berbaris antre, yang biasanya jadi alasan `contexere exec` tampak
menggantung. Ia juga wajib ketika menjalankan test suite terhadap pemasangan yang
hidup.

## Log audit

Setiap percobaan yang ditolak untuk mencetak sumber kredensial, oleh hook pra-alat atau
oleh `contexere_run`, menambah satu baris ke `audit.jsonl` di direktori data (di samping
`contexere.db`). Tiap baris berupa JSON dengan `time` (UTC, RFC 3339), `agent`, `action`
(`pre_hook` atau `mcp_run`), `source` (nama berkas, tidak pernah isinya), `destination`
dan `result` (`refused`). Berkasnya hanya ditambah di akhir, diputar pada 10 MB, dan tiga
berkas putaran terakhir tersimpan sebagai `audit.jsonl.1` sampai `audit.jsonl.3`. Kalau
log tidak bisa ditulis, penolakan tetap berjalan dan hook tidak mengeluh.

```sh
grep -c '"result":"refused"' ~/.contexere/audit.jsonl
```

## Perintah yang dijalankan lewat server MCP

| variabel | efeknya |
|---|---|
| `CONTEXERE_RUN_TIMEOUT_SECS` | Berapa lama `contexere_run` menunggu sebuah perintah. Bawaannya 60. |

Bawaannya ada di bawah semua batas waktu MCP host yang kami tahu, jadi perintah yang
macet kembali sebagai satu kalimat yang menyebut dirinya sendiri, bukan galat idle
timeout milik host. Naikkan kalau sebuah build memang butuh lebih lama, dan ingat host
punya batasnya sendiri: milik Cursor 120 detik, dan tidak ada yang bisa Contexere lakukan
untuk memperpanjangnya.

## Retensi

| variabel | efeknya |
|---|---|
| `CONTEXERE_TRACE_RETENTION_DAYS` | Berapa hari jejak eksekusi apa adanya disimpan. Bawaannya 7. |
| `CONTEXERE_SESSION_TTL` | Umur sesi, dalam menit |

Tahan jendela jejaknya tetap terbuka selagi sebuah pengukuran berjalan:

```sh
CONTEXERE_TRACE_RETENTION_DAYS=90 ...
```

Tujuh hari itu alasan tidak ada angka benchmark yang diterbitkan bisa diturunkan
ulang seminggu setelah ia diukur, termasuk oleh orang yang menerbitkannya.
Naikkan sebelum Anda mulai, bukan sesudah.

## Tekanan konteks

| variabel | efeknya |
|---|---|
| `CONTEXERE_CONTEXT_WINDOW` | Petunjuk ukuran jendela konteks, dalam token |
| `CONTEXERE_PRESSURE_WARN` | Ambang peringatan, sebagai bagian dari jendelanya |
| `CONTEXERE_PRESSURE_CRITICAL` | Ambang kritis |

Contexere memperkirakan seberapa penuh konteks sesinya lalu menyuntikkan peringatan
setelah ambang-ambang ini. Setel jendelanya agar cocok dengan model yang
sebenarnya Anda jalankan.

## Perilaku sesi

| variabel | efeknya |
|---|---|
| `CONTEXERE_FRESH` | Paksa sesi baru alih-alih melanjutkan yang ada |
| `CONTEXERE_CONTINUE` | Disetel secara internal oleh dispatcher untuk menandai sesi lanjutan |
| `CONTEXERE_SUBAGENT=1` | Mode subagent |
| `CONTEXERE_AGENT_ID` | Identitas agent, dicatat di setiap baris |

`CONTEXERE_AGENT_ID` yang perlu dipahami sebelum mengutip angka apa pun. Setiap baris
penyulingan membawanya, dan baris yang tercatat di bawah `terminal` adalah byte
TTY yang tidak pernah dibaca model mana pun. Mencampur baris itu dengan baris
hook pernah membuat 73% penghematan yang diterbitkan menjadi fiksi. Ketika
beberapa agent berjalan berdampingan, beri masing-masing id-nya sendiri.

## Loop

| variabel | efeknya |
|---|---|
| `CONTEXERE_LOOP_ID` | Pengenal loop. Alfanumerik dan tanda hubung, 64 karakter. |
| `CONTEXERE_LOOP_GOAL` | String tujuan, 500 karakter, tanpa metakarakter shell |
| `CONTEXERE_LOOP_BUDGET` | Anggaran token per iterasi, sampai 10 juta |
| `CONTEXERE_LOOP_ITERATION` | Nomor iterasi saat ini. Bawaannya 0. |

Lihat [Loop engineering](../integrations/loops.md).

## Keluaran

| variabel | efeknya |
|---|---|
| `CONTEXERE_QUIET=1` | Redam baris statistik di stderr pada mode pipa |
| `CONTEXERE_OUTPUT_JSON` | Keluaran JSON dari jalur pipa |
| `CONTEXERE_EXPORT_CSV` | Ekspor data sesi sebagai CSV saat sesi berakhir |

## Build dan internal

Bukan untuk disetel dengan tangan. Didaftar supaya melihat salah satunya di stack
trace atau di konfigurasi yang dihasilkan bukan lagi misteri.

| variabel | disetel oleh |
|---|---|
| `CONTEXERE_BIN` | Ditulis ke dalam plugin Hermes yang dihasilkan, menyebut jalur binary-nya |
| `CONTEXERE_CMD` | Perintah yang sedang diproses, jatuh ke `CMD` kalau kosong |
| `CONTEXERE_GIT_HASH`, `CONTEXERE_BUILD_DATE` | Dicap saat build, dilaporkan `contexere version` |
| `CONTEXERE_UNRELEASED_ENTRIES` | Dihitung `build.rs` dari `CHANGELOG.md`, jadi binary yang dibangun dari pohon tanpa tag mengatakannya di `contexere doctor` |
| `CONTEXERE_PI_PACKAGE_SOURCE` | Sumber paket untuk integrasi agent Pi |

## Benchmark

| variabel | efeknya |
|---|---|
| `CONTEXERE_BENCH_DB` | Basis data yang diputar ulang |
| `CONTEXERE_BENCH_ALL=1` | Putar ulang populasi yang lebih luas termasuk keluaran terminal |
| `CONTEXERE_BENCH_RTK` | Jalur ke binary `rtk`, menambahkan lengan adu langsung |

`CONTEXERE_BENCH_ALL` ada supaya harness-nya bisa menyebut populasi mana yang ia ukur,
bukan membiarkannya disimpulkan sendiri. Menyertakan keluaran terminal mencetak
79,1% sementara populasi yang menghadap model mencetak 43,3%, atas data yang
sama.
