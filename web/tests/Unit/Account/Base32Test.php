<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\Base32;
use PHPUnit\Framework\TestCase;

final class Base32Test extends TestCase
{
    public function test_rfc_4648_vectors_without_padding(): void
    {
        $vectors = ['' => '', 'f' => 'MY', 'fo' => 'MZXQ', 'foo' => 'MZXW6', 'foob' => 'MZXW6YQ', 'fooba' => 'MZXW6YTB', 'foobar' => 'MZXW6YTBOI'];
        foreach ($vectors as $plain => $encoded) {
            $this->assertSame($encoded, Base32::encode((string) $plain));
            if ($encoded !== '') {
                $this->assertSame((string) $plain, Base32::decode($encoded));
            }
        }
    }

    public function test_binary_round_trip(): void
    {
        $bytes = random_bytes(37);
        $this->assertSame($bytes, Base32::decode(Base32::encode($bytes)));
    }

    public function test_rejects_invalid_input(): void
    {
        foreach (['', 'my', 'MY=', 'M1', 'MZ', 'MZXW6YTBO0'] as $text) {
            $this->assertNull(Base32::decode($text), $text);
        }
    }
}
