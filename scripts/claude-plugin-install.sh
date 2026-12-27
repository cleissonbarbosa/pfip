#!/usr/bin/env bash
# Installs the PFIP plugin in Claude Code, end to end:
#   1. adds this repository as the `pfip` marketplace;
#   2. installs the `pfip@pfip` plugin;
#   3. creates a client token and stores it in the plugin's sensitive `token` option,
#      together with the service port read from `pfip mcp-config`;
#   4. checks the connection with `claude mcp list`.
# The token only lives in a shell variable and a pipe: it is never printed nor written to a file.
# Safe to run again: an already configured token is kept unless PLUGIN_NEW_TOKEN=1.
#
# Environment:
#   PFIP               command that runs the pfip CLI (default: cargo run --quiet -p pfip-cli --)
#   PLUGIN_TOKEN_NAME  token name, shown as the author in the audit trail (default: claude-code,
#                      or the next free claude-code-N when that name is taken)
#   PLUGIN_NEW_TOKEN   1 to replace the token already configured in the plugin
#   PFIP_HOME          isolated PFIP environment, as for any pfip command
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

read -r -a pfip <<< "${PFIP:-cargo run --quiet -p pfip-cli --}"
plugin_id="pfip@pfip"
mcp_server="plugin:pfip:pfip"

say() { printf '%s\n' "$*"; }
fail() {
  printf 'Erro: %s\n' "$*" >&2
  exit 1
}

command -v claude > /dev/null || fail "Claude Code (comando \`claude\`) não encontrado no PATH."
command -v python3 > /dev/null || fail "python3 não encontrado no PATH."

# Prints the first token name not present in `pfip token list`, revoked ones included:
# a revoked token keeps its name.
free_token_name() {
  local base="$1" names candidate n=2
  names="$("${pfip[@]}" token list | awk -F'\t' 'NR > 1 { print $1 }')"
  candidate="$base"
  while grep -qxF -- "$candidate" <<< "$names"; do
    candidate="$base-$n"
    n=$((n + 1))
  done
  printf '%s' "$candidate"
}

say "1/4 Adicionando este repositório como marketplace \`pfip\`..."
claude plugin marketplace add "$repo_root" > /dev/null

say "2/4 Instalando o plugin $plugin_id..."
claude plugin install "$plugin_id" > /dev/null

port="$("${pfip[@]}" mcp-config claude-code | sed -nE 's#.*127\.0\.0\.1:([0-9]+)/mcp.*#\1#p')"
[[ -n "$port" ]] || fail "não foi possível ler a porta do serviço com \`pfip mcp-config\`."

token_configured="$(claude plugin configure "$plugin_id" --json |
  python3 -I -c 'import json, sys; print("token" in json.load(sys.stdin).get("configured", []))')"

if [[ "$token_configured" == "True" && "${PLUGIN_NEW_TOKEN:-0}" != "1" ]]; then
  say "3/4 O plugin já tem um token; ele foi mantido. Para trocá-lo: make plugin-install PLUGIN_NEW_TOKEN=1"
  printf '{"port":"%s"}' "$port" | claude plugin configure "$plugin_id" --values-stdin > /dev/null
else
  if [[ -n "${PLUGIN_TOKEN_NAME:-}" ]]; then
    token_name="$PLUGIN_TOKEN_NAME"
    [[ "$(free_token_name "$token_name")" == "$token_name" ]] ||
      fail "já existe um token chamado '$token_name' (um token revogado também guarda o nome). Escolha outro: make plugin-install PLUGIN_TOKEN_NAME=<nome>"
  else
    token_name="$(free_token_name claude-code)"
    if [[ "$token_name" != "claude-code" ]]; then
      say "    O nome 'claude-code' já existe; o token novo vai se chamar '$token_name'."
      say "    Se não usa mais o token 'claude-code', revogue-o: pfip token revoke --name claude-code"
    fi
  fi

  say "3/4 Criando o token '$token_name' e guardando-o no plugin (porta $port)..."
  token="$("${pfip[@]}" token create --name "$token_name" | grep -oE 'pfip_[0-9a-f]{64}' || true)"
  [[ -n "$token" ]] || fail "o token não foi criado."
  printf '{"token":"%s","port":"%s"}' "$token" "$port" |
    claude plugin configure "$plugin_id" --values-stdin > /dev/null
  unset token
fi

say "4/4 Conferindo a conexão..."
servers="$(claude mcp list 2> /dev/null || true)"
status="$(grep -F "$mcp_server:" <<< "$servers" || true)"
say "    ${status:-$mcp_server: não apareceu em \`claude mcp list\`}"

if grep -qE '^pfip: ' <<< "$servers"; then
  say "Aviso: há também um servidor \`pfip\` adicionado com \`claude mcp add\`. Remova-o para não duplicar as ferramentas: claude mcp remove pfip"
fi

if grep -qF "Connected" <<< "$status"; then
  say "Pronto. Reinicie o Claude Code para carregar o plugin nas sessões já abertas."
else
  say "O plugin está instalado, mas o serviço não respondeu. Inicie-o com \`make serve\` e confira com: claude mcp list"
fi
