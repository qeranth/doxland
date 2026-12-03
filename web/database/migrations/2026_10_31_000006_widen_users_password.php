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
                DROP CONSTRAINT users_password_check,
                ADD CONSTRAINT users_password_check CHECK (
                    password ~ '^\$2y\$[0-9]{2}\$[./A-Za-z0-9]{53}$'
                    OR password ~ '^\$argon2id\$v=19\$m=[0-9]{4,7},t=[0-9]{1,2},p=[0-9]{1,2}\$[A-Za-z0-9+/]{16,86}\$[A-Za-z0-9+/]{16,86}$'
                )
            SQL);
    }
};
