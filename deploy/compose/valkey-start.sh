#!/bin/sh
# Starts Valkey with a single ACL user limited to immich.gg's key prefix.
set -eu

umask 077
cat > /tmp/users.acl <<ACL
user default off
user ${VALKEY_APP_USER} on >${VALKEY_APP_PASSWORD} ~${VALKEY_APP_PREFIX}* &${VALKEY_APP_PREFIX}* +@all -@dangerous +info
ACL
chown valkey /tmp/users.acl

exec docker-entrypoint.sh valkey-server \
    --aclfile /tmp/users.acl \
    --appendonly yes \
    --maxmemory 256mb \
    --maxmemory-policy volatile-lru
