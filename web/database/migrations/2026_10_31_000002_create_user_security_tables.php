<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            CREATE TABLE user_totp (
                user_id           uuid        PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
                secret_encrypted  text        NOT NULL,
                confirmed_at      timestamptz,
                last_used_step    bigint,
                created_at        timestamptz NOT NULL DEFAULT now(),
                updated_at        timestamptz NOT NULL DEFAULT now()
            )
            SQL);

        DB::statement(<<<'SQL'
            CREATE TABLE user_recovery_codes (
                id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
                user_id     uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
                code_hash   bytea       NOT NULL CHECK (octet_length(code_hash) = 32),
                used_at     timestamptz,
                created_at  timestamptz NOT NULL DEFAULT now(),
                UNIQUE (user_id, code_hash)
            )
            SQL);

        DB::statement(<<<'SQL'
            CREATE TABLE user_sessions (
                id            uuid        PRIMARY KEY DEFAULT uuidv7(),
                user_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
                key_hash      bytea       NOT NULL UNIQUE CHECK (octet_length(key_hash) = 32),
                ip_hash       bytea       NOT NULL CHECK (octet_length(ip_hash) = 16),
                user_agent    text        NOT NULL DEFAULT '' CHECK (char_length(user_agent) <= 160),
                created_at    timestamptz NOT NULL DEFAULT now(),
                last_seen_at  timestamptz NOT NULL DEFAULT now(),
                revoked_at    timestamptz
            )
            SQL);

        DB::statement('CREATE INDEX user_sessions_active ON user_sessions (user_id, last_seen_at DESC) WHERE revoked_at IS NULL');

        DB::statement(<<<'SQL'
            CREATE TABLE login_attempts (
                id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
                username    text        NOT NULL CHECK (char_length(username) <= 64),
                user_id     uuid        REFERENCES users (id) ON DELETE CASCADE,
                ip_hash     bytea       NOT NULL CHECK (octet_length(ip_hash) = 16),
                outcome     text        NOT NULL CHECK (outcome IN ('success', 'bad_credentials', 'banned', 'throttled', 'totp_required', 'totp_failed', 'totp_success')),
                created_at  timestamptz NOT NULL DEFAULT now()
            )
            SQL);

        DB::statement('CREATE INDEX login_attempts_user ON login_attempts (user_id, created_at DESC)');
        DB::statement('CREATE INDEX login_attempts_age  ON login_attempts (created_at)');
    }
};
