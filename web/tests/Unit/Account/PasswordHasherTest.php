<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\PasswordHasher;
use App\Core\MisconfiguredService;
use InvalidArgumentException;
use PHPUnit\Framework\TestCase;

final class PasswordHasherTest extends TestCase
{
    private static function hasher(int $memory = 1024, int $time = 1): PasswordHasher
    {
        return new PasswordHasher($memory, $time, 1);
    }

    public function test_hashes_are_argon2id_with_the_configured_parameters_and_verify(): void
    {
        $hash = self::hasher()->make('tangerine-orbit-7731');
        $this->assertMatchesRegularExpression(PasswordHasher::ARGON2ID, $hash);
        $this->assertSame(['memory' => 1024, 'time' => 1, 'threads' => 1], PasswordHasher::parameters($hash));
        $this->assertTrue(self::hasher()->check('tangerine-orbit-7731', $hash));
        $this->assertFalse(self::hasher()->check('tangerine-orbit-7732', $hash));
        $this->assertFalse(self::hasher()->needsRehash($hash));
        $this->assertTrue(self::hasher()->verifyConfiguration($hash));
        $this->assertSame('argon2id', self::hasher()->info($hash)['algoName']);
    }

    public function test_legacy_bcrypt_verifies_within_its_limit_and_always_needs_a_rehash(): void
    {
        $hash = password_hash(str_repeat('a', 72), PASSWORD_BCRYPT, ['cost' => 4]);
        $this->assertTrue(self::hasher()->check(str_repeat('a', 72), $hash));
        $this->assertFalse(self::hasher()->check(str_repeat('a', 72).'tail', $hash));
        $this->assertTrue(self::hasher()->needsRehash($hash));
        $this->assertFalse(self::hasher()->verifyConfiguration($hash));
        $nul = password_hash('abcdefghij', PASSWORD_BCRYPT, ['cost' => 4]);
        $this->assertFalse(self::hasher()->check("abcdefghij\0anything", $nul));
    }

    public function test_weaker_parameters_need_a_rehash_and_stronger_ones_do_not(): void
    {
        $weak = self::hasher(1024, 1)->make('tangerine-orbit-7731');
        $strong = self::hasher(4096, 2)->make('tangerine-orbit-7731');
        $this->assertTrue(self::hasher(2048, 1)->needsRehash($weak));
        $this->assertTrue(self::hasher(1024, 2)->needsRehash($weak));
        $this->assertFalse(self::hasher(2048, 1)->needsRehash($strong));
    }

    public function test_unknown_hash_formats_and_bad_input_never_verify(): void
    {
        $hasher = self::hasher();
        foreach (['', 'plain', md5('x'), '$argon2i$v=19$m=1024,t=1,p=1$c2FsdHNhbHRzYWx0$aGFzaGhhc2hoYXNoaGFzaGhhc2g', '$1$abc$def'] as $hash) {
            $this->assertFalse($hasher->check('x', $hash), $hash);
            $this->assertTrue($hasher->needsRehash($hash), $hash);
        }
        $hash = $hasher->make('x');
        $this->assertFalse($hasher->check('', $hash));
        $this->assertFalse($hasher->check(str_repeat('x', PasswordHasher::MAX_INPUT_BYTES + 1), $hash));
        $this->expectException(InvalidArgumentException::class);
        $hasher->make(str_repeat('x', PasswordHasher::MAX_INPUT_BYTES + 1));
    }

    public function test_parameters_are_range_checked_and_the_production_floor_is_known(): void
    {
        $this->assertTrue(self::hasher(65536, 3)->meetsProductionFloor());
        $this->assertFalse(self::hasher(65535, 3)->meetsProductionFloor());
        $this->assertFalse(self::hasher(65536, 2)->meetsProductionFloor());
        foreach ([[512, 1], [1024, 0], [1024, 21], [5_000_000, 1]] as [$memory, $time]) {
            try {
                self::hasher($memory, $time);
                $this->fail('accepted '.$memory.'/'.$time);
            } catch (MisconfiguredService) {
                $this->addToAssertionCount(1);
            }
        }
        foreach ([null, [], ['memory' => '1024', 'time' => 1, 'threads' => 1]] as $config) {
            try {
                PasswordHasher::fromConfig($config);
                $this->fail('accepted config');
            } catch (MisconfiguredService) {
                $this->addToAssertionCount(1);
            }
        }
    }
}
