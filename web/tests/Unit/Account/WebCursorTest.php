<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\WebCursor;
use Tests\TestCase;

final class WebCursorTest extends TestCase
{
    private const ID = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    public function test_round_trip(): void
    {
        $cursor = WebCursor::encode('users', 1793426600123456, self::ID);
        $this->assertMatchesRegularExpression('/\A'.WebCursor::PATTERN.'\z/', $cursor);
        $this->assertSame([1793426600123456, self::ID], WebCursor::decode('users', $cursor));
    }

    public function test_is_bound_to_purpose_and_tamper_evident(): void
    {
        $cursor = WebCursor::encode('users', 1793426600123456, self::ID);
        $this->assertNull(WebCursor::decode('audit', $cursor));
        $flipped = $cursor;
        $flipped[5] = $flipped[5] === 'A' ? 'B' : 'A';
        $this->assertNull(WebCursor::decode('users', $flipped));
        $this->assertNull(WebCursor::decode('users', 'short'));
        $this->assertNull(WebCursor::decode('users', str_repeat('A', 40)));
        $this->assertNull(WebCursor::decode('users', $cursor.'/x'));
    }
}
