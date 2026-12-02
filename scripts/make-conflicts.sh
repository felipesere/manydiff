#!/usr/bin/env bash
# Create a throwaway jj repo whose working copy has multi-sided conflicts,
# for trying out manydiff. Prints the repo path.
#
#   cd "$(scripts/make-conflicts.sh)" && manydiff
#
# Contents of the working copy (a merge of four branches off one base):
#   greeting.txt  4-sided conflict, one hunk
#   config.toml   4-sided conflict, two hunks
#   notes.md      3-sided conflict (one branch leaves it alone)
#   deps.toml     4-sided, one multi-line hunk: each branch bumps different
#                 dependencies, so the right merge takes lines from several sides
#   greet.rs      3-sided, one multi-line hunk: the signature, greeting and
#                 name handling each come from a different side
set -euo pipefail

dir="${1:-$(mktemp -d -t manydiff-conflicts)}"
mkdir -p "$dir"
cd "$dir"

jj() {
  command jj --quiet \
    --config user.name="manydiff test" \
    --config user.email="test@example.com" "$@"
}

jj git init

# Base commit.
cat > greeting.txt <<'EOF'
Hello, world!
EOF
cat > config.toml <<'EOF'
[server]
port = 8080
host = "localhost"

[logging]
level = "info"
EOF
cat > notes.md <<'EOF'
# Notes

Nothing here yet.
EOF
cat > deps.toml <<'EOF'
[dependencies]
anyhow = "1.0.70"
clap = "4.3"
serde = "1.0.160"
tokio = "1.28"
EOF
cat > greet.rs <<'EOF'
fn greet(name: &str) -> String {
    let greeting = "Hello";
    let punctuation = "!";
    format!("{greeting}, {name}{punctuation}")
}
EOF
jj commit -m "base"
base=$(jj log --no-graph -r @- -T change_id)

# branch <name> <greeting> <port> <level> <notes line|""> [<extra edit fn>]
branch() {
  jj new "$base" -m "$1"
  echo "$2" > greeting.txt
  sed -i.bak -e "s/^port = .*/port = $3/" -e "s/^level = .*/level = \"$4\"/" config.toml
  rm config.toml.bak
  if [ -n "$5" ]; then
    sed -i.bak -e "s/^Nothing here yet\./$5/" notes.md
    rm notes.md.bak
  fi
  if [ -n "${6:-}" ]; then "$6"; fi
  jj log --no-graph -r @ -T change_id
}

# Spanish: bumps anyhow and clap; translates the greeting and adds "¡".
spanish() {
  cat > deps.toml <<'EOF'
[dependencies]
anyhow = "1.0.80"
clap = "4.4"
serde = "1.0.160"
tokio = "1.28"
EOF
  cat > greet.rs <<'EOF'
fn greet(name: &str) -> String {
    let greeting = "¡Hola";
    let punctuation = "!";
    format!("{greeting}, {name}{punctuation}")
}
EOF
}

# French: bumps serde; adds an `excited` flag that changes the punctuation.
french() {
  cat > deps.toml <<'EOF'
[dependencies]
anyhow = "1.0.70"
clap = "4.3"
serde = "1.0.190"
tokio = "1.28"
EOF
  cat > greet.rs <<'EOF'
fn greet(name: &str, excited: bool) -> String {
    let greeting = "Hello";
    let punctuation = if excited { "!!" } else { "!" };
    format!("{greeting}, {name}{punctuation}")
}
EOF
}

# German: bumps tokio and adds regex; trims the name and documents the fn.
german() {
  cat > deps.toml <<'EOF'
[dependencies]
anyhow = "1.0.70"
clap = "4.3"
serde = "1.0.160"
tokio = "1.35"
regex = "1.10"
EOF
  cat > greet.rs <<'EOF'
/// Greets `name`, ignoring surrounding whitespace.
fn greet(name: &str) -> String {
    let name = name.trim();
    let greeting = "Hello";
    let punctuation = "!";
    format!("{greeting}, {name}{punctuation}")
}
EOF
}

# Italian: a smaller anyhow bump than Spanish (pick the newer one); greet.rs untouched.
italian() {
  cat > deps.toml <<'EOF'
[dependencies]
anyhow = "1.0.75"
clap = "4.3"
serde = "1.0.160"
tokio = "1.28"
EOF
}

a=$(branch "Switch to Spanish" "¡Hola, mundo!" 9000 debug "Spanish is the default now." spanish)
b=$(branch "Switch to French"  "Bonjour, le monde !" 8081 warn "French is the default now." french)
c=$(branch "Switch to German"  "Hallo, Welt!" 8082 error "German is the default now." german)
d=$(branch "Switch to Italian" "Ciao, mondo!" 7000 trace "" italian)

# Merging all four gives the conflicted working copy.
jj new "$a" "$b" "$c" "$d" -m "merge languages"

echo "$dir"
