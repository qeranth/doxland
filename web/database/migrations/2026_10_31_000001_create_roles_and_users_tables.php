<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            CREATE TABLE roles (
                name          text     PRIMARY KEY CHECK (name IN ('user', 'moderator', 'admin')),
                rank          smallint NOT NULL UNIQUE,
                requires_2fa  boolean  NOT NULL
            )
            SQL);

        DB::statement(<<<'SQL'
            INSERT INTO roles (name, rank, requires_2fa) VALUES ('user', 0, false), ('moderator', 50, true), ('admin', 100, true)
            SQL);

        DB::statement(<<<'SQL'
            CREATE TABLE users (
                id                   uuid        PRIMARY KEY DEFAULT uuidv7(),
                username             text        NOT NULL UNIQUE CHECK (username ~ '^[a-z0-9_]{3,24}$'),
                password             text        NOT NULL CHECK (password ~ '^\$2y\$[0-9]{2}\$[./A-Za-z0-9]{53}$'),
                role                 text        NOT NULL DEFAULT 'user' REFERENCES roles (name),
                locale               text        NOT NULL DEFAULT 'en' CHECK (locale IN ('en', 'tr')),
                created_at           timestamptz NOT NULL DEFAULT now(),
                updated_at           timestamptz NOT NULL DEFAULT now(),
                password_changed_at  timestamptz NOT NULL DEFAULT now(),
                last_login_at        timestamptz,
                banned_at            timestamptz,
                banned_by            uuid        REFERENCES users (id),
                ban_reason           text        CHECK (char_length(ban_reason) BETWEEN 1 AND 500),
                CHECK ((banned_at IS NULL) = (ban_reason IS NULL)),
                CHECK ((banned_at IS NULL) = (banned_by IS NULL))
            )
            SQL);

        DB::statement('CREATE INDEX users_created ON users (created_at DESC, id DESC)');
        DB::statement('CREATE INDEX users_username_prefix ON users (username text_pattern_ops)');
    }
};
