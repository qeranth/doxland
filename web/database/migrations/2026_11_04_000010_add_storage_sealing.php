<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            CREATE TABLE object_keys (
                domain      smallint    NOT NULL CHECK (domain BETWEEN 32 AND 63),
                ref         text        NOT NULL CHECK (ref ~ '^[0-9A-Za-z_./:-]{1,64}$'),
                gen         integer     NOT NULL CHECK (gen >= 1),
                wrapped     bytea       NOT NULL CHECK (octet_length(wrapped) = 81 AND substr(wrapped, 1, 4) = '\x44585731'::bytea),
                created_at  timestamptz NOT NULL DEFAULT now(),
                PRIMARY KEY (domain, ref)
            )
            SQL);
        DB::statement('CREATE INDEX object_keys_gen ON object_keys (gen, domain)');

        DB::statement(<<<'SQL'
            DO $$
            DECLARE c record;
            BEGIN
                FOR c IN SELECT conname FROM pg_constraint
                         WHERE conrelid = 'users'::regclass AND contype = 'c'
                           AND (pg_get_constraintdef(oid) LIKE '%ban_reason%' OR conname = 'users_password_check')
                LOOP
                    EXECUTE format('ALTER TABLE users DROP CONSTRAINT %I', c.conname);
                END LOOP;
            END
            $$
            SQL);
        DB::statement(<<<'SQL'
            ALTER TABLE users
                ADD COLUMN auth_scheme smallint NOT NULL DEFAULT 1 CHECK (auth_scheme IN (1, 2)),
                ADD COLUMN auth_verifier bytea CHECK (octet_length(auth_verifier) = 32),
                ADD COLUMN vault_wrap_sealed bytea CHECK (octet_length(vault_wrap_sealed) = 116 AND substr(vault_wrap_sealed, 1, 4) = '\x44585331'::bytea),
                ADD COLUMN vault_v integer NOT NULL DEFAULT 0 CHECK (vault_v >= 0),
                ADD COLUMN ban_reason_sealed bytea CHECK (octet_length(ban_reason_sealed) BETWEEN 111 AND 2095
                                                          AND substr(ban_reason_sealed, 1, 4) = '\x44585331'::bytea),
                ADD COLUMN ban_v integer NOT NULL DEFAULT 0 CHECK (ban_v >= 0),
                ADD CONSTRAINT users_password_check CHECK (
                    (auth_scheme = 1
                        AND auth_verifier IS NULL
                        AND (password ~ '^\$2y\$[0-9]{2}\$[./A-Za-z0-9]{53}$'
                             OR password ~ '^\$argon2id\$v=19\$m=[0-9]{4,7},t=[0-9]{1,2},p=[0-9]{1,2}\$[A-Za-z0-9+/]{16,86}\$[A-Za-z0-9+/]{16,86}$'))
                    OR (auth_scheme = 2 AND password = '' AND auth_verifier IS NOT NULL AND vault_wrap_sealed IS NOT NULL AND vault_v >= 1)
                ),
                ADD CONSTRAINT users_ban_reason_length CHECK (char_length(ban_reason) BETWEEN 1 AND 500),
                ADD CONSTRAINT users_ban_state CHECK (
                    (banned_at IS NULL) = (ban_reason IS NULL AND ban_reason_sealed IS NULL)
                    AND (ban_reason IS NULL OR ban_reason_sealed IS NULL)
                    AND (banned_at IS NULL) = (banned_by IS NULL)
                )
            SQL);

        DB::statement(<<<'SQL'
            ALTER TABLE user_totp
                ALTER COLUMN secret_encrypted DROP NOT NULL,
                ADD COLUMN secret_sealed bytea CHECK (octet_length(secret_sealed) BETWEEN 51 AND 115 AND substr(secret_sealed, 1, 4) = '\x44585331'::bytea),
                ADD COLUMN secret_v integer NOT NULL DEFAULT 0 CHECK (secret_v >= 0),
                ADD CONSTRAINT user_totp_secret_one CHECK (num_nonnulls(secret_encrypted, secret_sealed) = 1)
            SQL);

        DB::statement(<<<'SQL'
            ALTER TABLE user_recovery_codes
                ADD COLUMN scheme smallint NOT NULL DEFAULT 1 CHECK (scheme IN (1, 2))
            SQL);

        DB::statement(<<<'SQL'
            ALTER TABLE user_sessions
                DROP COLUMN ip_hash,
                ADD COLUMN summary_sealed bytea CHECK (octet_length(summary_sealed) BETWEEN 111 AND 223 AND substr(summary_sealed, 1, 4) = '\x44585331'::bytea)
            SQL);

        DB::statement(<<<'SQL'
            ALTER TABLE login_attempts
                ALTER COLUMN username DROP NOT NULL,
                ALTER COLUMN ip_hash DROP NOT NULL,
                ADD COLUMN username_tag bytea CHECK (octet_length(username_tag) = 16),
                ADD COLUMN ip_tag bytea CHECK (octet_length(ip_tag) = 16),
                ADD CONSTRAINT login_attempts_username_one CHECK (username IS NULL OR username_tag IS NULL)
            SQL);

        DB::statement(<<<'SQL'
            ALTER TABLE admin_audit
                ADD COLUMN details_sealed bytea CHECK (substr(details_sealed, 1, 4) = '\x44585331'::bytea AND octet_length(details_sealed) >= 111)
            SQL);

        DB::statement(<<<'SQL'
            ALTER TABLE user_passkeys
                ALTER COLUMN name DROP NOT NULL,
                ADD COLUMN name_sealed bytea CHECK (octet_length(name_sealed) BETWEEN 111 AND 319 AND substr(name_sealed, 1, 4) = '\x44585331'::bytea),
                ADD CONSTRAINT user_passkeys_name_one CHECK (num_nonnulls(name, name_sealed) = 1)
            SQL);
    }
};
