<?php

declare(strict_types=1);

use Illuminate\Database\Migrations\Migration;
use Illuminate\Support\Facades\DB;

return new class extends Migration
{
    public function up(): void
    {
        DB::statement(<<<'SQL'
            ALTER TABLE login_attempts
                DROP CONSTRAINT login_attempts_outcome_check,
                ADD CONSTRAINT login_attempts_outcome_check CHECK (outcome IN (
                    'success', 'bad_credentials', 'banned', 'throttled', 'totp_required', 'totp_failed', 'totp_success',
                    'passkey_success', 'passkey_failed', 'passkey_suspended', 'second_factor_passkey'
                ))
            SQL);
    }
};
