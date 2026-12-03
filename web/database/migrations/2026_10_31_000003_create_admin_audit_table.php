<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            CREATE TABLE admin_audit (
                seq             bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
                at              timestamptz NOT NULL,
                actor_id        uuid        NOT NULL REFERENCES users (id),
                actor_username  text        NOT NULL,
                action          text        NOT NULL CHECK (action ~ '^[a-z_]+(\.[a-z_]+)+$'),
                target_type     text        NOT NULL CHECK (char_length(target_type) BETWEEN 1 AND 32),
                target_id       text        NOT NULL CHECK (char_length(target_id) BETWEEN 1 AND 64),
                details         jsonb       NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(details) = 'object'),
                ip_hash         bytea       NOT NULL CHECK (octet_length(ip_hash) = 16),
                prev_hash       bytea       NOT NULL CHECK (octet_length(prev_hash) = 32),
                hash            bytea       NOT NULL UNIQUE CHECK (octet_length(hash) = 32)
            )
            SQL);

        DB::statement(<<<'SQL'
            CREATE OR REPLACE FUNCTION admin_audit_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN
                RAISE EXCEPTION 'admin_audit is append-only';
            END
            $$
            SQL);

        DB::statement(<<<'SQL'
            CREATE TRIGGER admin_audit_no_update BEFORE UPDATE OR DELETE ON admin_audit
                FOR EACH ROW EXECUTE FUNCTION admin_audit_append_only()
            SQL);

        DB::statement(<<<'SQL'
            CREATE TRIGGER admin_audit_no_truncate BEFORE TRUNCATE ON admin_audit
                FOR EACH STATEMENT EXECUTE FUNCTION admin_audit_append_only()
            SQL);
    }
};
