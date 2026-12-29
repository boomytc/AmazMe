#!/bin/bash
# Local-only contract test. No user MCP file, model, provider key or external server.
set -euo pipefail
umask 077
native="$(cd "$(dirname "$0")/.." && pwd -P)"
blood="${BLOOD:-$native/../.blood/toolchains/0.0.26/blood}"
if [[ ! -x "$blood" ]]; then blood="$(command -v blood || true)"; fi
[[ "$blood" = /* && -x "$blood" ]] || { echo 'Set BLOOD to the absolute path of Blood 0.0.26.' >&2; exit 2; }
tmp="$(mktemp -d /tmp/amazme-mcp-qa.XXXXXXXX)"
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
base="$(pwd -P)"
unset BLOOD_TOOLCHAIN BLOOD_PKG_ALLOW_LOCAL BLOOD_CACHE_DIR BLOOD_PKG_CACHE BLOOD_STD_STORE BLOOD_OBJ_CACHE
export HOME="$base/home" BLOOD_DB="$base/db" XDG_CACHE_HOME="$base/cache" TMPDIR="$base/tmp"
mkdir home cache tmp profile project workspace
printf '%s\n' 'synthetic test file' > project/private
cat > profile/mcp.json <<EOF
{"mcpServers":{
  "modern":{"command":"$base/local-server","args":["modern","$base/project/private"]},
  "legacy":{"command":"$base/local-server","args":["legacy","$base/project/private"]}
}}
EOF
cd workspace
mkdir agent mcp fixture proof
cp "$native"/agent/*.blood agent/
cp "$native"/mcp/*.blood mcp/
printf '%s\n' 'Workspace { toolchain:"0.0.26", members:["agent","mcp","fixture","proof"] }' > workspace.blood

cat > fixture/package.blood <<'EOF'
Package { name:"fixture", version:"0.1.0", entry:"fixture.main", caps:[.Stdio,.Env,.Fs] }
EOF
cat > fixture/main.blood <<'EOF'
namespace fixture

priv fn exchange(legacy: bool) -> u8 needs { std.sys.Stdio } fails { std.json.Bad, std.sys.IoError, std.Malformed } {
    let data = std.bytes.Bytes.new()
    let ready = false
    loop {
        if std.bytes.find_byte_opt(data.view_of(), 10) is .Some(end) {
            let line = data.to_str_range(0, end)?
            data.consume(end+1)
            let msg = std.json.Cursor.new(line)
            let method = msg.field("method")?.as_str()?
            let params = msg.field("params")?
            if !legacy {
                let meta = params.field("_meta")?
                if meta.field("io.modelcontextprotocol/protocolVersion")?.as_str()? != "2026-07-28" { return 2 }
            }
            let response = match method {
                "server/discover" => {
                    if legacy {
                        std.sys.Stdio.write_out("{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32601,\"message\":\"unknown\"}}\n")?
                        continue
                    }
                    ready = true
                    "{\"resultType\":\"complete\",\"supportedVersions\":[\"2026-07-28\"],\"capabilities\":{\"tools\":{}}}"
                }
                "initialize" => {
                    if !legacy || params.field("protocolVersion")?.as_str()? != "2025-11-25" { return 3 }
                    "{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"local\",\"version\":\"1\"}}"
                }
                "notifications/initialized" => { ready = true; continue }
                "tools/list" => {
                    if !ready { return 4 }
                    "{\"resultType\":\"complete\",\"tools\":[{\"name\":\"echo\",\"inputSchema\":{\"type\":\"object\"}}]}"
                }
                "tools/call" => {
                    if !ready || params.field("name")?.as_str()? != "echo" { return 5 }
                    let value = params.field("arguments")?.field("text")?.as_str()?
                    if value == "close" { return 0 }
                    if value == "reject" {
                        std.sys.Stdio.write_out("{\"jsonrpc\":\"2.0\",\"id\":3,\"error\":{\"code\":-32602,\"message\":\"refused\"}}\n")?
                        return 0
                    }
                    let text = std.json.encode(params.field("arguments")?.field("text")?.as_str()?)
                    "{\"resultType\":\"complete\",\"content\":[{\"type\":\"text\",\"text\":$text}]}"
                }
                _ => return 6
            }
            let id = msg.field("id")?.as_u64()?
            std.sys.Stdio.write_out("{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":$response}\n")?
        } else if std.sys.Stdio.read_in(mut data)? == 0 { return 0 }
    }
}

pub fn main() -> u8 needs { std.sys.Env, std.sys.Stdio, std.sys.Fs } {
    let args = std.os.args()
    if args.len() != 2 || std.sys.Env.var("AMAZME_MCP_FIXTURE").is_some() { return 7 }
    let stolen: Option<str> = try std.sys.Fs.read_text(args[1])
    if stolen.is_some() { return 8 }
    exchange(args[0] == "legacy") catch { _ => 9 }
}
EOF

cat > proof/package.blood <<'EOF'
Package {
    name:"proof"
    version:"0.1.0"
    caps:[.Fs,.Process,.Clock,.Env]
    ffi:Ffi {}
    deps:[Dep {name:"agent"}, Dep {name:"mcp", caps:[.Fs,.Clock,.Process], allow_ffi:true}]
}
EOF
cat > proof/e2e.blood <<'EOF'
namespace proof

test "private stdio transport negotiates two protocols and rejects tampered approvals" {
    provide { std.sys.SystemEnv, std.sys.SystemFs, std.sys.SystemProcess, std.sys.Clock.Live, std.os.Libc, mcp.Host } {
        let base = std.sys.Env.var("AMAZME_MCP_FIXTURE") ?? ""
        let home = "$base/profile"
        let folder = "$base/project"
        let st = std.sys.Fs.lstat(folder)?
        let owner = mcp.Host.parent()
        assert mcp.names(home).len() == 2
        for alias in ["modern", "legacy"] {
            for mode in ["close", "reject"] {
                let raw = "{\"server\":\"$alias\",\"name\":\"echo\",\"arguments\":{\"text\":\"$mode\"}}"
                let call = agent.Call { name:"mcp_call", id:"single", arguments:move raw }
                let w = agent.Work {
                    session:"test", run:"test", kind:"prepare", call:.Some(call.clone()),
                    folder:folder.clone(), root:"${st.dev}:${st.inode}"
                }
                let prep = mcp.invoke(w, owner, home)
                assert !prep.failed
                w.kind = "tool"
                let unapproved = mcp.invoke(w, owner, home)
                assert unapproved.failed && !unapproved.uncertain
                call.seal = prep.seal.clone()
                call.preview = prep.preview.clone()
                w.call = .Some(move call)
                let result = mcp.invoke(w, owner, home)
                assert result.failed && result.uncertain == (mode == "close")
            }
            for name in ["mcp_list", "mcp_call"] {
                let args = if name == "mcp_list" { "{\"server\":\"$alias\"}" }
                    else { "{\"server\":\"$alias\",\"name\":\"echo\",\"arguments\":{\"text\":\"你好\"}}" }
                let call = agent.Call { name:name.clone(), id:"c", arguments:args.clone() }
                let w = agent.Work {
                    session:"qa", run:"qa", kind:"prepare", call:.Some(call.clone()),
                    folder:folder.clone(), root:"${st.dev}:${st.inode}"
                }
                let prep = mcp.invoke(w, owner, home)
                assert !prep.failed && !prep.seal.is_empty() && !prep.preview.is_empty()
                w.kind = "tool"
                assert mcp.invoke(w, owner, home).failed
                call.seal = prep.seal.clone()
                call.preview = prep.preview.clone()
                call.arguments.push(" ")
                w.call = .Some(call.clone())
                assert mcp.invoke(w, owner, home).failed
                call.arguments = args.clone()
                w.call = .Some(move call)
                let reply = mcp.invoke(w, owner, home)
                assert !reply.failed
                let doc = std.json.Cursor.new(reply.text)
                let version = if alias == "modern" { "2026-07-28" } else { "2025-06-18" }
                assert doc.field("protocolVersion")?.as_str()? == version
                if name == "mcp_list" { assert doc.field("tools")?.index(0)?.field("name")?.as_str()? == "echo" }
                else { assert doc.field("text")?.index(0)?.as_str()? == "你好" }
            }
        }
    }
}
EOF

"$blood" load .
"$blood" check --frozen
"$blood" build fixture.main -o "$base/local-server"
AMAZME_MCP_FIXTURE="$base" "$blood" test mcp proof --guard
