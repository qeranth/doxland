<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\PasswordPolicy;
use Tests\TestCase;

final class PasswordPolicyTest extends TestCase
{
    public function test_accepts_a_reasonable_password(): void
    {
        $this->assertNull(PasswordPolicy::violation('tangerine-orbit-7731', 'alice_01'));
        $this->assertNull(PasswordPolicy::violation(str_repeat('ğ', 36), 'alice_01'));
    }

    public function test_length_is_counted_in_characters_from_ten_to_one_hundred_twenty_eight(): void
    {
        $this->assertSame('password_too_short', PasswordPolicy::violation('short1234', 'alice_01'));
        $this->assertSame('password_too_short', PasswordPolicy::violation(str_repeat('ğ', 9), 'alice_01'));
        $this->assertNull(PasswordPolicy::violation(str_repeat('ğ', 10).'7', 'alice_01'));
        $this->assertNull(PasswordPolicy::violation(str_repeat('x7', 64), 'alice_01'));
        $this->assertSame('password_too_long', PasswordPolicy::violation(str_repeat('x7', 64).'z', 'alice_01'));
        $this->assertNull(PasswordPolicy::violation(str_repeat('ğ', 127).'1', 'alice_01'));
        $this->assertSame('password_too_long', PasswordPolicy::violation(str_repeat('ğ', 129), 'alice_01'));
        $this->assertSame('password_too_long', PasswordPolicy::violation(str_repeat('a', 5000), 'alice_01'));
    }

    public function test_hash_shaped_input_is_refused_so_it_is_never_stored_verbatim(): void
    {
        $this->assertSame('password_invalid', PasswordPolicy::violation('$2y$12$'.str_repeat('a', 53), 'alice_01'));
        $this->assertSame('password_invalid', PasswordPolicy::violation(password_hash('x', PASSWORD_ARGON2ID, ['memory_cost' => 1024, 'time_cost' => 1, 'threads' => 1]), 'alice_01'));
    }

    public function test_rejects_username_common_and_control_characters(): void
    {
        $this->assertSame('password_is_username', PasswordPolicy::violation('long_user_name', 'long_user_name'));
        $this->assertSame('password_is_username', PasswordPolicy::violation('LONG_USER_NAME', 'long_user_name'));
        $this->assertSame('password_common', PasswordPolicy::violation('1234567890', 'alice_01'));
        $this->assertSame('password_common', PasswordPolicy::violation('QWERTYUIOP', 'alice_01'));
        $this->assertSame('password_invalid', PasswordPolicy::violation("tangerine\0orbit", 'alice_01'));
        $this->assertSame('password_invalid', PasswordPolicy::violation("tangerine\norbit", 'alice_01'));
        $this->assertSame('password_invalid', PasswordPolicy::violation("tangerine\xC3orbit", 'alice_01'));
        $this->assertSame('password_invalid', PasswordPolicy::violation("tangerine\u{2028}orbit", 'alice_01'));
        $this->assertSame('password_invalid', PasswordPolicy::violation("tangerine\u{85}orbit", 'alice_01'));
    }

    public function test_ships_the_top_ten_thousand_list(): void
    {
        $lines = file(resource_path('data/common-passwords.txt'), FILE_IGNORE_NEW_LINES);
        $this->assertIsArray($lines);
        $this->assertCount(10000, $lines);
    }
}
