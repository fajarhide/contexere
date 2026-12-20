# Key protection demo (#1315). Renders media/demo-keys.gif from real output.
#
# Render it from the repo root:   cargo build --release   &&   vhs media/demo-keys.tape
# media/demo-keys-setup.sh builds a throwaway project with random fake keys in an
# empty HOME, so nothing on screen comes from a real machine.
#
# Beats:
#   1. the .env an agent would read, then the same read the way the agent gets it.
#      Piped, because an agent's tool output is never a terminal; on a terminal
#      `contexere exec` streams the command as is (#1000).
#   2. the key moves into the vault; a program gets it, the screen never shows it.
#   3. `contexere scan` finds the key an earlier session already sent.
#
# Typed into fish (setup writes its config) so each `# comment` gets its own colour.

Output media/demo-keys.gif

Set Shell bash
Set FontSize 20
Set Width 1180
Set Height 720
Set Padding 24
Set Theme "Dracula"
Set TypingSpeed 35ms

Hide
Type "source media/demo-keys-setup.sh && exec fish"
Enter
Sleep 500ms
Type "clear"
Enter
Show
Sleep 400ms

Type "cat .env"
Enter
Sleep 2200ms

Type "contexere exec cat .env | cat    # what your agent receives"
Enter
Sleep 3500ms

Type "clear"
Enter
Type "grep ^OPENAI_API_KEY= .env | cut -d= -f2- | contexere vault set openai"
Enter
Sleep 1200ms
Type "contexere vault list"
Enter
Sleep 1800ms
Type "contexere run --env OPENAI_API_KEY=vault:openai -- ./app.sh"
Enter
Sleep 3000ms

Type "clear"
Enter
Type "contexere scan    # keys your agents already sent"
Enter
Sleep 5000ms
