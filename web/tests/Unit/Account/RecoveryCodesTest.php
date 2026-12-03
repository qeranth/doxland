<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\RecoveryCodes;
use Tests\TestCase;

final class RecoveryCodesTest extends TestCase
{
    public function test_generates_ten_distinct_formatted_codes(): void
    {
        $codes = RecoveryCodes::generate();
        $this->assertCount(10, $codes);
        $this->assertCount(10, array_unique($codes));
        foreach ($codes as $code) {
            $this->assertMatchesRegularExpression('/\A[a-z2-7]{4}-[a-z2-7]{4}-[a-z2-7]{4}\z/', $code);
        }
    }

    public function test_normalisation(): void
    {
        $this->assertSame('abcd2345efgh', RecoveryCodes::normalise('ABCD-2345-efgh'));
        $this->assertSame('abcd2345efgh', RecoveryCodes::normalise('abcd 2345 efgh'));
        $this->assertNull(RecoveryCodes::normalise('abcd-2345-efg1'));
        $this->assertNull(RecoveryCodes::normalise('abcd-2345'));
        $this->assertNull(RecoveryCodes::normalise('123456'));
    }

    public function test_hash_is_keyed_by_the_app_key(): void
    {
        $hash = RecoveryCodes::hashHex('abcd2345efgh');
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{64}\z/', $hash);
        $this->assertNotSame(hash('sha256', 'abcd2345efgh'), $hash);
        config(['app.key' => 'base64:'.base64_encode(str_repeat("\x01", 32))]);
        $this->assertNotSame($hash, RecoveryCodes::hashHex('abcd2345efgh'));
    }
}
