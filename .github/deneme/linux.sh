#!/bin/bash
# Ubuntu kapsayıcısında, yönetici olmayan kullanıcıyla: kurulum → model → yanıt
export DEBIAN_FRONTEND=noninteractive; apt-get update -qq; apt-get install -y -qq curl git libgomp1 libvulkan1 ca-certificates python3 >/dev/null 2>&1
. /etc/os-release; echo "DENEY $PRETTY_NAME  libssl: $(ls /usr/lib/x86_64-linux-gnu/libssl.so.* | xargs -n1 basename | tr '\n' ' ')"
useradd -m asus; cp /depo/target/debug/feride /usr/local/bin/feride
su asus -c 'bash -s' <<'U'
cd ~; feride setup llama 2>&1 | tr "\r" "\n" | grep -a "✓\|✗\|kitaplık\|deneniyor" | sort -u | sed 's/^/DENEY kurulum: /'
S=$(find ~/.feride/bin/llama-cpp -name llama-server -type f | head -1); echo "DENEY $($S --version 2>&1 | head -1)"; ls $(dirname "$S") | grep "ssl\|crypto" | sed 's/^/DENEY yanında: /'
mkdir -p ~/.feride/models; curl -fsSL -o ~/.feride/models/q.gguf https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/qwen2.5-0.5b-instruct-q4_k_m.gguf
sed -i "s|^auto_start = false|auto_start = true\nselected = \"$HOME/.feride/models/q.gguf\"|" ~/.feride/config.toml
feride serve >/dev/null 2>&1 & sleep 25
P=$(python3 -c "import json;print(json.load(open('$HOME/.feride/run/instance.json'))['port'])"); echo "DENEY sunucu: $(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:$P/)"
grep -a "llama\|kitaplı\|depo\|model" ~/.feride/logs/feride.log* | tail -6 | cut -c1-220 | sed 's/^/DENEY günlük: /'
ps ax -o args | grep "[l]lama-server" | head -1 | cut -c1-160 | sed 's/^/DENEY çalışan: /'
U
