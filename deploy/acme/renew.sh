#!/bin/bash
# Compile a new immutable TLS pair and switch it into service only after verification.
set -euo pipefail
umask 077
config=/etc/glass-dms-acme
state=/var/lib/glass-dms-acme
lib=/usr/local/lib/glass-dms-acme
image=certbot/dns-cloudflare@sha256:34ff7178615b444b6b7d5fe5e69c760c15fa5eaf138a0e3931542c2bc28a5a54
source "$config/config"
: "${MAIL_NAME:?}" "${DNS_ZONE:?}" "${ACME_EMAIL:?}" "${CERTBOT_DIR:?}"
[[ $MAIL_NAME =~ ^[a-z0-9-]+(\.[a-z0-9-]+)+$ && ( $MAIL_NAME == "$DNS_ZONE" || $MAIL_NAME == *."$DNS_ZONE" ) ]]
runtime=$(mktemp -d /run/glass-dms-acme.XXXXXX)
cleanup() {
    rm -rf -- "$runtime"
    if [[ -n ${tmp:-} ]]; then rm -rf -- "$tmp"; fi
}
tmp=
trap cleanup EXIT
credential="$config/provider"
if [[ -n ${GLASS_CONTAINER:-} ]]; then
    docker exec "$GLASS_CONTAINER" /app/glass-dms --acme-export > "$runtime/bundle"
    if [[ ! -s $runtime/bundle ]]; then
        echo "Certificate renewal disabled in Domain services"
        [[ ${1:-renew} == renew ]] && exit 0 || exit 1
    fi
    IFS= read -r DNS_PROVIDER < "$runtime/bundle"
    credential="$runtime/provider"
    tail -n +2 "$runtime/bundle" > "$credential"
    rm "$runtime/bundle"
fi
[[ -s $credential && $(stat -c %u:%a "$credential") == 0:600 ]] || { echo "Expected root-only provider credentials (0600)" >&2; exit 1; }
[[ -d $CERTBOT_DIR ]] || install -d -m 0700 "$CERTBOT_DIR"
install -d -m 0700 "$state" "$state/logs" "$state/work"
exec 9>"$state/lock"
flock -n 9
container=(docker run --rm --cap-drop=ALL --security-opt=no-new-privileges
    -e MAIL_NAME="$MAIL_NAME" -e DNS_ZONE="$DNS_ZONE"
    -v "$credential:/run/provider:ro" -v "$lib/godaddy.py:/run/godaddy.py:ro"
    -v "$CERTBOT_DIR:/etc/letsencrypt" -v "$state/work:/var/lib/letsencrypt" -v "$state/logs:/var/log/letsencrypt")
case $DNS_PROVIDER in
    godaddy) provider=(--manual --preferred-challenges dns
        --manual-auth-hook 'python /run/godaddy.py auth'
        --manual-cleanup-hook 'python /run/godaddy.py cleanup') ;;
    cloudflare) provider=(--dns-cloudflare --dns-cloudflare-credentials /run/provider --dns-cloudflare-propagation-seconds 90) ;;
    *) echo "Unsupported DNS provider" >&2; exit 1 ;;
esac
args=(certonly --non-interactive --agree-tos --email "$ACME_EMAIL"
    --cert-name "$MAIL_NAME" --domains "$MAIL_NAME" --keep-until-expiring
    --no-directory-hooks "${provider[@]}")
case ${1:-renew} in
    test) "${container[@]}" "$image" "${args[@]}" --dry-run; exit ;;
    renew) "${container[@]}" "$image" "${args[@]}" ;;
    publish) ;;
    *) echo 'Use test, renew or publish' >&2; exit 1 ;;
esac
live="$CERTBOT_DIR/live/$MAIL_NAME"
openssl verify -purpose sslserver -verify_hostname "$MAIL_NAME" -untrusted "$live/chain.pem" "$live/cert.pem"
openssl x509 -in "$live/cert.pem" -checkend 3600 -noout
out="$state/published"
install -d -m 0755 "$out"
version=$(sha256sum "$live/fullchain.pem" | cut -d' ' -f1)
if [[ $(readlink "$out/current" || true) != "$version" ]]; then
    tmp=$(mktemp -d "$out/.pair.XXXXXX")
    install -m 0444 "$live/fullchain.pem" "$tmp/cert.pem"
    openssl pkcs8 -topk8 -nocrypt -in "$live/privkey.pem" -out "$tmp/key.pem"
    openssl x509 -in "$tmp/cert.pem" -pubkey -noout > "$tmp/public"
    openssl pkey -in "$tmp/key.pem" -pubout | cmp - "$tmp/public"
    rm "$tmp/public"
    chown 10001:10001 "$tmp/key.pem"
    chmod 0400 "$tmp/key.pem"
    chmod 0755 "$tmp"
    if [[ ! -d $out/$version ]]; then mv -T "$tmp" "$out/$version"; fi
    ln -sfn "$version" "$out/.next"
    mv -Tf "$out/.next" "$out/current"
    echo "Published validated TLS certificate for $MAIL_NAME"
fi
if [[ -n ${LEGACY_CONTAINER:-} && $(cat "$state/legacy-version" 2>/dev/null || true) != "$version" ]]; then
    [[ $(docker inspect -f '{{.State.Running}}' "$LEGACY_CONTAINER" 2>/dev/null || true) == true ]] || exit 0
    docker exec "$LEGACY_CONTAINER" postfix reload
    docker exec "$LEGACY_CONTAINER" doveadm reload
    printf '%s\n' "$version" >"$state/legacy-version"
fi
