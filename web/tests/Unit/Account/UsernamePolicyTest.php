<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\UsernamePolicy;
use App\Models\User;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Tests\TestCase;

final class UsernamePolicyTest extends TestCase
{
    use RefreshDatabase;

    public function test_normalises_ascii_case_only(): void
    {
        $this->assertSame('alice_01', UsernamePolicy::normalise('Alice_01'));
        $this->assertSame('İnci', UsernamePolicy::normalise('İnci'));
        $this->assertSame('username_format', UsernamePolicy::violation(UsernamePolicy::normalise('İnci')));
    }

    public function test_format_rules(): void
    {
        foreach (['ab', str_repeat('a', 25), 'has space', 'dash-name', 'dot.name', 'ünal', "nul\0x", ''] as $name) {
            $this->assertSame('username_format', UsernamePolicy::violation($name), $name);
        }
        $this->assertNull(UsernamePolicy::violation('abc'));
        $this->assertNull(UsernamePolicy::violation(str_repeat('z', 24)));
    }

    public function test_reserved_names_are_refused(): void
    {
        foreach (UsernamePolicy::RESERVED as $name) {
            $this->assertSame('username_reserved', UsernamePolicy::violation($name));
        }
    }

    public function test_taken_and_retired_names_are_refused(): void
    {
        $user = new User;
        $user->forceFill(['username' => 'taken_name', 'password' => 'tangerine-orbit-7731', 'role' => 'user', 'locale' => 'en'])->save();
        DB::insert('INSERT INTO retired_usernames (username) VALUES (?)', ['retired_name']);
        $this->assertSame('username_taken', UsernamePolicy::violation('taken_name'));
        $this->assertSame('username_taken', UsernamePolicy::violation(UsernamePolicy::normalise('TAKEN_NAME')));
        $this->assertSame('username_taken', UsernamePolicy::violation('retired_name'));
    }
}
