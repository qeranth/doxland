<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            CREATE TABLE retired_usernames (
                username    text        PRIMARY KEY CHECK (username ~ '^[a-z0-9_]{3,24}$'),
                retired_at  timestamptz NOT NULL DEFAULT now()
            )
            SQL);
    }
};
