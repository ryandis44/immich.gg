#!/bin/sh
# Runs once, on an empty data volume: one role and database each for immich.gg and Keycloak.
set -eu

psql -v ON_ERROR_STOP=1 -U postgres \
    -v app_db="$IGG_DB_NAME" -v app_user="$IGG_DB_USER" -v app_password="$IGG_DB_PASSWORD" \
    -v kc_password="$KC_DB_PASSWORD" <<'SQL'
CREATE ROLE :"app_user" LOGIN PASSWORD :'app_password';
CREATE DATABASE :"app_db" OWNER :"app_user";
CREATE ROLE keycloak LOGIN PASSWORD :'kc_password';
CREATE DATABASE keycloak OWNER keycloak;
SQL
