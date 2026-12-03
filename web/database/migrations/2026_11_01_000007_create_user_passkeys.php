<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement('ALTER TABLE users ADD COLUMN webauthn_handle bytea UNIQUE CHECK (octet_length(webauthn_handle) = 32)');

        DB::statement(<<<'SQL'
            CREATE TABLE user_passkeys (
                id               uuid        PRIMARY KEY DEFAULT uuidv7(),
                user_id          uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
                credential_id    bytea       NOT NULL UNIQUE CHECK (octet_length(credential_id) BETWEEN 16 AND 1023),
                public_key       bytea       NOT NULL CHECK (octet_length(public_key) BETWEEN 44 AND 1024),
                algorithm        smallint    NOT NULL CHECK (algorithm IN (-8, -7, -257)),
                sign_count       bigint      NOT NULL DEFAULT 0 CHECK (sign_count BETWEEN 0 AND 4294967295),
                backup_eligible  boolean     NOT NULL,
                backup_state     boolean     NOT NULL,
                discoverable     boolean     NOT NULL,
                passwordless     boolean     NOT NULL DEFAULT false,
                transports       text[]      NOT NULL DEFAULT '{}'::text[]
                                             CHECK (transports <@ ARRAY['usb', 'nfc', 'ble', 'internal', 'hybrid', 'smart-card']::text[]),
                name             text        NOT NULL CHECK (char_length(name) BETWEEN 1 AND 64),
                created_at       timestamptz NOT NULL DEFAULT now(),
                last_used_at     timestamptz,
                suspended_at     timestamptz,
                CHECK (NOT backup_state OR backup_eligible),
                CHECK (NOT passwordless OR discoverable)
            )
            SQL);

        DB::statement('CREATE INDEX user_passkeys_user ON user_passkeys (user_id, created_at DESC)');
    }
};
