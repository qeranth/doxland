\set ON_ERROR_STOP on
SELECT format('CREATE ROLE doxland_core LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 48 PASSWORD %L', :'core_password')
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'doxland_core') \gexec
SELECT format('CREATE ROLE doxland_web LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 48 PASSWORD %L', :'web_password')
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'doxland_web') \gexec
SELECT format('CREATE ROLE doxland_monitor LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 3 IN ROLE pg_monitor PASSWORD %L', :'monitor_password')
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'doxland_monitor') \gexec
SELECT format('CREATE ROLE %I LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT %s', r, l)
FROM (VALUES ('doxland_pay_owner', 2), ('doxland_pay', 24), ('doxland_tg_owner', 2), ('doxland_tg', 24), ('doxland_core_owner', 2), ('doxland_web_owner', 2)) AS roles (r, l)
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = r) \gexec
ALTER ROLE doxland_core NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 48;
ALTER ROLE doxland_web NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 48;
ALTER ROLE doxland_monitor NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 3;
ALTER ROLE doxland_pay_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 2;
ALTER ROLE doxland_pay LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 24;
ALTER ROLE doxland_tg_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 2;
ALTER ROLE doxland_tg LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 24;
ALTER ROLE doxland_core_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 2;
ALTER ROLE doxland_web_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 2;
ALTER ROLE doxland_core_owner SET search_path = core;
ALTER ROLE doxland_web_owner SET search_path = web;
ALTER ROLE doxland_pay_owner SET search_path = pay;
ALTER ROLE doxland_pay SET search_path = pay;
ALTER ROLE doxland_tg_owner SET search_path = tg;
ALTER ROLE doxland_tg SET search_path = tg;
ALTER ROLE doxland_pay SET statement_timeout = '15s';
ALTER ROLE doxland_tg SET statement_timeout = '15s';
ALTER ROLE doxland_pay SET idle_in_transaction_session_timeout = '30s';
ALTER ROLE doxland_tg SET idle_in_transaction_session_timeout = '30s';
ALTER ROLE doxland_monitor SET statement_timeout = '10s';
ALTER ROLE doxland_monitor SET default_transaction_read_only = on;
ALTER ROLE doxland_core SET search_path = core;
ALTER ROLE doxland_web SET search_path = web;
ALTER ROLE doxland_core SET statement_timeout = '15s';
ALTER ROLE doxland_web SET statement_timeout = '15s';
REVOKE CONNECT ON DATABASE postgres FROM PUBLIC;
REVOKE CONNECT ON DATABASE template1 FROM PUBLIC;
SELECT 'CREATE DATABASE doxland OWNER postgres TEMPLATE template0 ENCODING ''UTF8'' LOCALE_PROVIDER builtin BUILTIN_LOCALE ''C.UTF-8'' LOCALE ''C.UTF-8'''
WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = 'doxland') \gexec
REVOKE ALL ON DATABASE doxland FROM PUBLIC;
GRANT CONNECT ON DATABASE doxland TO doxland_core, doxland_web, doxland_monitor, doxland_pay_owner, doxland_pay, doxland_tg_owner, doxland_tg,
  doxland_core_owner, doxland_web_owner;
\connect doxland
DROP SCHEMA IF EXISTS public;
SELECT 'CREATE SCHEMA core AUTHORIZATION doxland_core' WHERE NOT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'core') \gexec
SELECT 'CREATE SCHEMA web AUTHORIZATION doxland_web' WHERE NOT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'web') \gexec
CREATE SCHEMA IF NOT EXISTS pay AUTHORIZATION doxland_pay_owner;
CREATE SCHEMA IF NOT EXISTS tg AUTHORIZATION doxland_tg_owner;
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA core;
CREATE SCHEMA IF NOT EXISTS stats AUTHORIZATION postgres;
CREATE EXTENSION IF NOT EXISTS pg_stat_statements WITH SCHEMA stats;
REVOKE ALL ON SCHEMA stats FROM PUBLIC;
GRANT USAGE ON SCHEMA stats TO doxland_monitor;
ALTER ROLE doxland_monitor IN DATABASE doxland SET search_path = stats, pg_catalog;
REVOKE ALL ON SCHEMA core, web, pay, tg FROM PUBLIC;
GRANT USAGE ON SCHEMA pay TO doxland_pay;
GRANT USAGE ON SCHEMA tg TO doxland_tg;
