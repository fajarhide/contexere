# Apa yang dilindungi, dan apa yang tidak

Contexere berdiri di antara agent dan tiga hal yang tidak boleh ia lihat: kunci di vault,
berkas kredensial di disk, dan rahasia yang tercetak di keluaran perintah. Halaman ini
menjelaskan apa yang dijamin untuk masing-masing, apa yang harus dipercaya agar jaminan itu
berlaku, dan celah yang sudah kami ketahui. Baca bagian celah sebelum mengandalkannya.

Contexere bukan sandbox. Ia membaca apa yang diminta agent ke host-nya untuk dijalankan dan
apa yang kembali, lalu bisa menolak atau menulis ulang keduanya. Program yang dijalankan agent
tetap bisa membuka berkas apa pun yang bisa dibuka akun pengguna Anda.

## Yang dijamin

Jaminan ini berlaku di host yang menuruti penolakan pre-hook (lihat
[Celah yang sudah diketahui](#celah-yang-sudah-diketahui) untuk host yang tidak), dan selama
`CONTEXERE_PASSTHROUGH` tidak diset.

- **Perintah shell yang akan mencetak sumber kredensial ditolak sebelum jalan.** Sumbernya:
  folder vault, cadangan config yang di-adopt, berkas `.env` dan `.envrc`,
  `~/.aws/credentials`, `gh/hosts.yml`, `~/.docker/config.json`, `~/.kube/config`,
  `.netrc`, `.pgpass`, `.npmrc`, `.pypirc`, `.git-credentials`, `.htpasswd`, kunci privat
  ssh, `*.tfvars`, `*.p12`, `*.pfx`, berkas `*.key` dan `*.pem` privat, serta berkas bernama
  seperti `secret`, `credential` atau `creds`. Perintah yang seluruh keluarannya bisa memuat
  kredensial juga dihitung: `crontab -l`, `systemctl cat`, `docker inspect` tanpa format,
  dan pencarian identity vault di keychain. Pembungkus (`sudo`, `env`, `eval`, `sh -c`,
  `xargs` dan lainnya) tidak menyembunyikan pembacanya. Tambahkan sumber Anda sendiri lewat
  `CONTEXERE_SECRET_SOURCES`.
- **Agent tidak bisa memanggil `contexere run`**, baik dari shell maupun dari tool MCP
  `contexere_run`. Perintah itu memasukkan kunci vault ke proses yang dikendalikan agent.
  Kunci hanya sampai ke program lewat entri MCP yang ditulis `contexere vault adopt`, yang
  dijalankan oleh host, sehingga nilainya tidak pernah masuk ke konteks agent.
- **Di Claude Code, Write, Edit dan MultiEdit ke folder vault ditolak**, baik lewat path yang
  disebut agent maupun lewat path asli di balik sebuah link. Di Hermes hal yang sama berlaku
  untuk `write_file` dan `patch`.
- **Tool MCP `contexere_run` menerapkan penolakan yang sama di semua host**, dan keluarannya
  melewati redaksi.
- **Kunci tersimpan terenkripsi.** Satu berkas [age](https://age-encryption.org) per kunci.
  Identity yang membukanya ada di keychain OS, atau di berkas mode 600 kalau Anda memilih
  `CONTEXERE_VAULT_BACKEND=file`.
- **Rahasia di keluaran yang ditulis ulang Contexere disamarkan.** Nilai yang diberikan ke nama
  seperti `PASSWORD`, `TOKEN` atau `API_KEY`, dan token dengan awalan penerbit yang dikenal
  (`sk-ant-`, `ghp_`, `github_pat_`, `AKIA`, `xoxb-`), menjadi `[REDACTED]`. Identity age
  disamarkan di setiap tool yang dilihat post-hook. Aturan lengkapnya ada di
  [Membaca penanda](../use/markers.md).
- **Setiap penolakan dicatat**, menurut nama dan tidak pernah menurut nilai, di
  `audit.jsonl` di data home. Berkasnya dirotasi di 10 MB dan menyimpan tiga salinan lama.
- **Tidak ada isi repositori yang mengatur Contexere.** Pengaturan hanya datang dari berkas
  config dan environment miliknya sendiri, jadi meng-clone repositori tidak bisa mengubah apa
  yang ditolak atau disembunyikannya.

## Yang dipercaya

- **Host.** Host harus memanggil hook yang dipasang dan menuruti penolakan. Contexere tidak
  bisa memeriksa ini dari dalam hook.
- **Siapa pun yang mengatur environment host.** `CONTEXERE_PASSTHROUGH=1` mematikan pipeline
  beserta semua penolakannya. Itu disengaja: variabel ini adalah kontrol untuk pengukuran
  sebelum dan sesudah. `CONTEXERE_DEV_ENV` membebaskan berkas `.env` yang Anda daftarkan.
- **Akun pengguna Anda.** Berkas identity mode 600 bisa dibaca oleh apa pun yang berjalan atas
  nama Anda, lewat jalan yang tidak pernah dilihat guard. Keychain bisa bertanya dulu sebelum
  menyerahkan identity; berkas tidak bisa. `contexere doctor` menampilkan backend yang Anda
  pakai.
- **Keychain OS dan library `age`.**
- **Binary yang Anda pasang.** Rilis sejak 0.7.7 membawa bukti asal yang ditandatangani; cek
  dengan `gh attestation verify` seperti di
  [SECURITY.md](https://github.com/fajarhide/contexere/blob/main/SECURITY.md).

## Celah yang sudah diketahui

Semua ini nyata hari ini. Kalau ada issue yang melacaknya, nomornya disebut.

- **Program yang dijalankan agent ada di luar guard.** `python3 -c 'print(open(...).read())'`
  di dalam berkas skrip, tes yang membaca `.env`, atau langkah build yang mencetak config-nya:
  guard menilai baris perintah yang ditunjukkan kepadanya, jadi pembaca satu tingkat di
  bawahnya lolos. Redaksi keluaran menjadi satu-satunya lapisan yang tersisa.
- **Sebagian host tidak menerima penolakan.** Host yang hanya memakai server MCP (Cline, Roo,
  OpenCode, VS Code, Zed, Copilot, Antigravity) sama sekali tidak punya pre-hook, jadi tool
  shell milik host itu tidak dijaga dan hanya `contexere_run` yang menolak. Hook shell Cursor
  menerima penolakan dalam format yang didokumentasikan Cursor, tetapi tool berkasnya tidak
  di-hook.
- **Tool tulis dan edit di luar Claude Code dan Hermes tidak ditolak.** Codex `apply_patch` dan Gemini
  `write_file` bisa menulis ke folder vault.
- **Read, Grep dan WebFetch tidak ditolak.** Di Claude Code keluarannya melewati redaksi
  berbasis bentuk, jadi berkas kredensial yang dibaca dengan tool Read sampai ke agent apa
  adanya. Hanya identity age yang disamarkan di sana.
- **Redaksi bekerja menurut nama dan bentuk.** Rahasia di bawah nama yang tidak dikenalnya,
  atau token tanpa awalan penerbit, lolos. Redaksi juga menyembunyikan sebagian nilai yang
  bukan rahasia (#1307).
- **Sebagian keluaran dikirim apa adanya.** Perintah yang dilaporkan host gagal, dan keluaran
  Claude Code sebesar 30.000 byte atau lebih, kembali tanpa diubah: host tidak mengizinkan
  hook menggantinya.
- **Disk Anda menyimpan apa yang terlewat oleh redaksi.** Penyimpanan trace lokal menyimpan
  keluaran perintah utuh selama tujuh hari (`CONTEXERE_TRACE_RETENTION_DAYS`). Keluaran itu
  melewati redaksi yang sama sebelum disimpan, jadi rahasia yang tidak dikenali redaksi
  tersimpan di sana apa adanya.
- **Pemakaian kunci belum dicatat.** Log audit mencatat penolakan; ia tidak mencatat setiap kali
  server MCP yang di-adopt dijalankan dengan sebuah kunci (#1098).
- **Tes kebocoran kami sendiri punya batas.** Uji canary ujung ke ujung
  ([Testing](https://omni.weekndlabs.com/docs/develop/testing)) menanam sebuah kunci di balik host sungguhan lalu
  mencarinya di transcript, log dan config host itu, dalam bentuk mentah, escape JSON,
  percent-encoding dan base64. Kebocoran berupa base64 di dalam base64, di berkas terkompresi,
  terpecah antar baris atau di berkas UTF-16 tidak akan ketemu.
- **Identity yang hilang membawa kuncinya.** Tidak ada pemulihan. Simpan salinan sendiri untuk
  kunci yang tidak bisa Anda dapatkan lagi.

## Melaporkan celah

Kalau Anda menemukan cara melewati salah satu jaminan di atas, laporkan secara privat lewat
[security advisory](https://github.com/fajarhide/contexere/security/advisories/new), bukan
issue publik. Celah yang sudah tercantum di sini boleh dibuka sebagai issue biasa.
