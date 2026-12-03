<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            CREATE OR REPLACE FUNCTION users_directory_bump() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN
                IF NEW.role IS DISTINCT FROM OLD.role
                    OR NEW.username IS DISTINCT FROM OLD.username
                    OR (NEW.banned_at IS NULL) IS DISTINCT FROM (OLD.banned_at IS NULL) THEN
                    NEW.directory_version := GREATEST(NEW.directory_version, OLD.directory_version + 1);
                END IF;
                RETURN NEW;
            END
            $$
            SQL);
        DB::statement('CREATE TRIGGER users_directory_bump BEFORE UPDATE OF role, username, banned_at ON users FOR EACH ROW EXECUTE FUNCTION users_directory_bump()');
        DB::statement("UPDATE users SET directory_version = directory_version + 1 WHERE role <> 'user'");
    }
};
