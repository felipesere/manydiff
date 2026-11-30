#!/usr/bin/env bash
# Creates a jj repo whose working copy is a 4-parent merge with several
# conflicted files, each with multiple N-sided hunks.
#
# usage: scripts/make-demo-repo.sh [dir]   (default: ./demo-repo)
set -euo pipefail

dir="${1:-demo-repo}"
if [ -e "$dir" ]; then
  echo "$dir already exists; remove it first" >&2
  exit 1
fi
mkdir -p "$dir"
cd "$dir"
jj git init --quiet

change_id() { jj log --no-graph -r "$1" -T change_id; }

# --- base ---------------------------------------------------------------
cat > config.toml <<'EOF'
[server]
host = "localhost"
port = 8080
workers = 4

[logging]
level = "info"
format = "text"
EOF
cat > greet.rs <<'EOF'
fn greet(name: &str) -> String {
    format!("Hello, {name}")
}

fn farewell(name: &str) -> String {
    format!("Bye, {name}")
}

fn main() {
    println!("{}", greet("world"));
}
EOF
printf 'alpha\nbeta\ngamma\n' > list.txt
jj commit --quiet -m "base: initial project"
base=$(change_id @-)

# --- four sides -----------------------------------------------------------
side() { # side <n> <message>
  jj new --quiet "$base" -m "$2"
}

side 1 "server: bump port and workers

Production needs more headroom. Port moves to 9000 to avoid the
clash with the metrics exporter."
sed -i.bak -e 's/port = 8080/port = 9000/' -e 's/workers = 4/workers = 16/' config.toml
sed -i.bak -e 's/Hello, {name}/Hello there, {name}/' greet.rs
printf 'alpha\nbeta\ngamma\ndelta\n' > list.txt
rm -f ./*.bak
s1=$(change_id @)

side 2 "logging: switch to json

Structured logs are required by the new log pipeline (see OPS-123)."
sed -i.bak -e 's/format = "text"/format = "json"/' -e 's/workers = 4/workers = 8/' config.toml
sed -i.bak -e 's/Bye, {name}/Goodbye, {name}!/' greet.rs
printf 'alpha\nBETA\ngamma\n' > list.txt
rm -f ./*.bak
s2=$(change_id @)

side 3 "greet: localise greetings"
sed -i.bak -e 's/Hello, {name}/Hola, {name}/' -e 's/Bye, {name}/Adiós, {name}/' greet.rs
sed -i.bak -e 's/level = "info"/level = "debug"/' -e 's/port = 8080/port = 8081/' config.toml
printf 'alpha\nbeta\ngamma\nepsilon\n' > list.txt
rm -f ./*.bak
s3=$(change_id @)

side 4 "tweak everything a bit

A deliberately noisy change touching every file, so the demo has
4-sided conflicts."
sed -i.bak -e 's/host = "localhost"/host = "0.0.0.0"/' -e 's/level = "info"/level = "warn"/' \
  -e 's/port = 8080/port = 80/' config.toml
sed -i.bak -e 's/Hello, {name}/Hi, {name}/' -e 's/greet("world")/greet("jj")/' greet.rs
printf 'alpha\nbeta\nGAMMA\nzeta\n' > list.txt
rm -f ./*.bak
s4=$(change_id @)

# --- the merge -------------------------------------------------------------
jj new --quiet "$s1" "$s2" "$s3" "$s4" -m "merge everything"
echo "Created $(pwd)"
jj resolve --list || true
