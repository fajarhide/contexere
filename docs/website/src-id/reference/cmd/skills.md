# `contexere skills`

Menunjukkan kapan salinan skill di sebuah agent sudah tidak sama dengan folder sumber Anda.

```sh
contexere skills status
contexere skills status --json
```

Skill Anda disimpan di satu folder, `<config_home>/skills/`, satu direktori per skill
berisi `SKILL.md` dan file lainnya. `contexere skills status` membandingkan folder itu
dengan salinan di Claude Code (`~/.claude/skills/`, atau `CLAUDE_CONFIG_DIR`) dan Codex
(`~/.codex/skills/`, atau `CODEX_HOME`). Hasilnya satu baris per skill per agent. Perintah
ini hanya membaca. Memasang skill ke agent belum menjadi bagian dari perintah ini.

## Status

| status | artinya |
|---|---|
| `in sync` | Salinan agent sama dengan yang dipasang, dan sumber belum berubah sejak itu |
| `edited in the host` | Salinan agent berbeda dari yang dipasang |
| `missing in the host` | Pernah dipasang, dan salinan di agent sudah hilang |
| `newer in the source` | Sumber berubah sejak dipasang |
| `not installed` | Tidak ada catatan pemasangan untuk agent ini |

Salinan yang diedit menang atas sumber yang lebih baru, karena memasang ulang akan
menghapus editan itu.

## File lock

`<config_home>/skills.lock.json` mencatat digest yang diterima tiap agent:

```json
{ "version": 1, "agents": { "claude": { "my-skill": "<sha256 hex>" } } }
```

Digest adalah SHA-256 dari semua file di direktori skill, path relatifnya dan isinya,
jadi urutan file tidak berpengaruh. Status tidak pernah menulis file lock.

## Flag

| flag | efek |
|---|---|
| `--json` | Untuk mesin: `{"rows": [{"skill", "agent", "state"}]}` |
| `--help`, `-h` | Bantuan |
