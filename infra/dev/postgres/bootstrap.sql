\set ON_ERROR_STOP on
SET log_min_error_statement = panic;
REVOKE CONNECT ON DATABASE postgres FROM PUBLIC;
SELECT format('CREATE ROLE %I LOGIN', r) FROM unnest(ARRAY['doxland_core', 'doxland_web', 'doxland_pay_owner', 'doxland_pay', 'doxland_tg_owner', 'doxland_tg']) AS r
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = r) \gexec
ALTER ROLE doxland_core LOGIN CREATEDB NOSUPERUSER NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT -1;
ALTER ROLE doxland_web LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT -1;
ALTER ROLE doxland_pay_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 16;
ALTER ROLE doxland_pay LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 64;
ALTER ROLE doxland_tg_owner LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 16;
ALTER ROLE doxland_tg LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 64;
SELECT format('ALTER ROLE doxland_core PASSWORD %L', :'core_password') \gexec
SELECT format('ALTER ROLE doxland_web PASSWORD %L', :'web_password') \gexec
SELECT format('ALTER ROLE doxland_pay_owner PASSWORD %L', :'pay_owner_password') \gexec
SELECT format('ALTER ROLE doxland_pay PASSWORD %L', :'pay_password') \gexec
SELECT format('ALTER ROLE doxland_tg_owner PASSWORD %L', :'tg_owner_password') \gexec
SELECT format('ALTER ROLE doxland_tg PASSWORD %L', :'tg_password') \gexec
ALTER ROLE doxland_core SET search_path = core;
ALTER ROLE doxland_web SET search_path = web;
ALTER ROLE doxland_pay_owner SET search_path = pay;
ALTER ROLE doxland_pay SET search_path = pay;
ALTER ROLE doxland_tg_owner SET search_path = tg;
ALTER ROLE doxland_tg SET search_path = tg;
ALTER ROLE doxland_core SET statement_timeout = '30s';
ALTER ROLE doxland_web SET statement_timeout = '30s';
ALTER ROLE doxland_pay SET statement_timeout = '15s';
ALTER ROLE doxland_tg SET statement_timeout = '15s';
ALTER ROLE doxland_pay SET idle_in_transaction_session_timeout = '30s';
ALTER ROLE doxland_tg SET idle_in_transaction_session_timeout = '30s';
SELECT format('CREATE DATABASE %I OWNER %I TEMPLATE template0 ENCODING ''UTF8'' LOCALE_PROVIDER builtin BUILTIN_LOCALE ''C.UTF-8'' LOCALE ''C.UTF-8''', d, o)
FROM (VALUES ('doxland', 'doxland_admin'), ('doxland_web_test', 'doxland_admin'), ('doxland_core_test', 'doxland_core'),
             ('doxland_pay_test', 'doxland_admin'), ('doxland_tg_test', 'doxland_admin')) AS dbs (d, o)
WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = d) \gexec
REVOKE ALL ON DATABASE doxland FROM PUBLIC;
REVOKE ALL ON DATABASE doxland_web_test FROM PUBLIC;
REVOKE ALL ON DATABASE doxland_core_test FROM PUBLIC;
REVOKE ALL ON DATABASE doxland_pay_test FROM PUBLIC;
REVOKE ALL ON DATABASE doxland_tg_test FROM PUBLIC;
GRANT CONNECT ON DATABASE doxland TO doxland_core, doxland_web, doxland_pay_owner, doxland_pay, doxland_tg_owner, doxland_tg;
GRANT CONNECT ON DATABASE doxland_web_test TO doxland_web;
GRANT CONNECT ON DATABASE doxland_core_test TO doxland_core;
GRANT CONNECT ON DATABASE doxland_pay_test TO doxland_pay_owner, doxland_pay;
GRANT CONNECT ON DATABASE doxland_tg_test TO doxland_tg_owner, doxland_tg;
GRANT CREATE ON DATABASE doxland_pay_test TO doxland_pay_owner;
GRANT CREATE ON DATABASE doxland_tg_test TO doxland_tg_owner;
\connect doxland
DROP SCHEMA IF EXISTS public;
CREATE SCHEMA IF NOT EXISTS core AUTHORIZATION doxland_core;
CREATE SCHEMA IF NOT EXISTS web AUTHORIZATION doxland_web;
CREATE SCHEMA IF NOT EXISTS pay AUTHORIZATION doxland_pay_owner;
CREATE SCHEMA IF NOT EXISTS tg AUTHORIZATION doxland_tg_owner;
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA core;
REVOKE ALL ON SCHEMA core, web, pay, tg FROM PUBLIC;
GRANT USAGE ON SCHEMA pay TO doxland_pay;
GRANT USAGE ON SCHEMA tg TO doxland_tg;
\connect doxland_web_test
DROP SCHEMA IF EXISTS public;
CREATE SCHEMA IF NOT EXISTS web AUTHORIZATION doxland_web;
\connect doxland_pay_test
DROP SCHEMA IF EXISTS public;
\connect doxland_tg_test
DROP SCHEMA IF EXISTS public;
