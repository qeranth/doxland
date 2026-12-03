<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            ALTER TABLE users
                ADD COLUMN theme text NOT NULL DEFAULT 'classic' CHECK (theme IN ('classic', 'green', 'amber', 'ice', 'white')),
                ADD COLUMN shortcuts boolean NOT NULL DEFAULT true,
                ADD COLUMN directory_version bigint NOT NULL DEFAULT 1 CHECK (directory_version >= 0),
                ADD COLUMN directory_synced bigint NOT NULL DEFAULT 0 CHECK (directory_synced >= 0),
                ADD CONSTRAINT users_directory_order CHECK (directory_synced <= directory_version)
            SQL);
        DB::statement('CREATE INDEX users_directory_pending ON users (id) WHERE directory_synced < directory_version');
    }
};
