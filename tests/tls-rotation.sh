#!/bin/bash
# Exercise the real Rust listeners using a throwaway CA, secrets and storage.
set -euo pipefail
dir=$(mktemp -d)
cd "$dir"
container=
cleanup() {
    if [[ -n $container ]]; then docker rm -f "$container" >/dev/null; fi
    rm -rf "$dir"
}
trap cleanup EXIT
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj /CN=TestCA -keyout ca.key -out ca.pem -days 1 2>/dev/null
openssl rand 32 >sync.key
openssl rand -hex 24 >password
for pair in first bad second; do
    mkdir "$pair"
    host=mail.example.org
    if [[ $pair == bad ]]; then host=wrong.example.org; fi
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$host" -keyout "$pair/key.pem" -out request 2>/dev/null
    openssl x509 -req -in request -CA ca.pem -CAkey ca.key -CAcreateserial -out "$pair/cert.pem" -days 1 -extfile <(echo "subjectAltName=DNS:$host") 2>/dev/null
    chmod 444 "$pair/key.pem"
done
chmod 444 sync.key password
# Only the test artifacts inside this private temporary directory are mounted.
mkdir mount
mv first bad second ca.pem sync.key password mount/
cd mount
ln -s first current
container=$(docker run --rm -d -v "$PWD:/fixture:ro" --tmpfs /data:uid=10001,mode=700 -p 127.0.0.1::10993 -p 127.0.0.1::10465 \
    -e GLASS_NATIVE=1 -e GLASS_SANDBOX=1 -e MAIL_HOST=pilot.invalid -e GLASS_TLS_SERVER_NAME=mail.example.org \
    -e GLASS_BOOTSTRAP_EMAIL=admin@example.org -e GLASS_SYNC_KEY_FILE=/fixture/sync.key -e GLASS_PASSWORD_FILE=/fixture/password \
    -e GLASS_TLS_CERT=/fixture/current/cert.pem -e GLASS_TLS_KEY=/fixture/current/key.pem -e SSL_CERT_FILE=/fixture/ca.pem "${IMAGE:-glass-dms:local}")
fingerprint() {
    openssl x509 -noout -fingerprint -sha256 "$@"
}
verify() {
    local want
    want=$(fingerprint -in "$1/cert.pem")
    for port in 10993 10465; do
        endpoint=$(docker port "$container" "$port/tcp")
        got=$(openssl s_client -connect "$endpoint" -servername mail.example.org -CAfile ca.pem -verify_return_error -verify_hostname mail.example.org </dev/null 2>/dev/null | fingerprint)
        [[ $got == "$want" ]]
    done
}
sleep 3
verify first
ln -sfn bad current
sleep 31
verify first
ln -sfn second current
sleep 31
verify second
echo "IMAPS and SMTPS retained the valid pair and reloaded its replacement."
