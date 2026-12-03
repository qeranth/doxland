<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\ReturnPath;
use PHPUnit\Framework\TestCase;

final class ReturnPathTest extends TestCase
{
    public function test_keeps_account_and_admin_paths(): void
    {
        foreach (['/account', '/account/api-keys', '/admin/users/alice_01', '/admin/pastes/Ab3dE5gH9jK1'] as $path) {
            $this->assertSame($path, ReturnPath::sanitise($path));
        }
    }

    public function test_rejects_everything_else(): void
    {
        foreach (['//evil.example', 'https://evil.example/account', '/account/../admin', '/account?x=1', '/accounts', '/admin//x', '/account/a b', "/account\n", '\\\\evil', null, 42, '/p/Ab3dE5gH9jK1'] as $path) {
            $this->assertSame('/account', ReturnPath::sanitise($path));
        }
    }

    public function test_from_url_requires_the_same_origin(): void
    {
        $this->assertSame('/account/sessions', ReturnPath::fromUrl('http://127.0.0.1/account/sessions', 'http://127.0.0.1'));
        $this->assertSame('/account', ReturnPath::fromUrl('http://127.0.0.1.evil/account/sessions', 'http://127.0.0.1'));
        $this->assertSame('/account', ReturnPath::fromUrl('https://evil.example/account/sessions', 'http://127.0.0.1'));
    }
}
