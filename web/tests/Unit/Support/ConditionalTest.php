<?php

declare(strict_types=1);

namespace Tests\Unit\Support;

use App\Support\Http\Conditional;
use Carbon\CarbonImmutable;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class ConditionalTest extends TestCase
{
    public function test_entity_tag_lists_follow_the_rfc_grammar_and_limits(): void
    {
        $this->assertSame([['weak' => false, 'tag' => 'a'], ['weak' => true, 'tag' => 'b,c']], Conditional::entityTags('"a", W/"b,c"'));
        $this->assertSame('*', Conditional::entityTags(' * '));
        $this->assertSame([['weak' => false, 'tag' => '']], Conditional::entityTags('""'));
        foreach (['a', '"a', 'w/"a"', '"a" "b"', '"a",,', '"a\\"b"', '"'.chr(0x7F).'"', '*, "a"'] as $bad) {
            $this->assertNull(Conditional::entityTags($bad), $bad);
        }
        $this->assertNotNull(Conditional::entityTags(implode(',', array_fill(0, 16, '"x"'))));
        $this->assertNull(Conditional::entityTags(implode(',', array_fill(0, 17, '"x"'))));
        $this->assertNull(Conditional::entityTags('"'.str_repeat('a', 1023).'"'));
    }

    public function test_http_dates_round_trip_and_reject_other_forms(): void
    {
        $time = CarbonImmutable::parse('2026-10-31T09:00:00.987654Z');
        $this->assertSame('Sat, 31 Oct 2026 09:00:00 GMT', Conditional::httpDate($time));
        $this->assertSame('2026-10-31T09:00:00+00:00', Conditional::parseHttpDate('Sat, 31 Oct 2026 09:00:00 GMT')?->toIso8601String());
        foreach (['Sun, 31 Oct 2026 09:00:00 GMT', 'Sat, 31 Oct 2026 09:00:00 UTC', 'Sat, 31 Oct 2026 25:00:00 GMT', 'sat, 31 oct 2026 09:00:00 GMT', 'Sat, 1 Oct 2026 09:00:00 GMT'] as $bad) {
            $this->assertNull(Conditional::parseHttpDate($bad), $bad);
        }
        $this->assertTrue(Conditional::notModifiedSince('Sat, 31 Oct 2026 09:00:00 GMT', $time));
        $this->assertFalse(Conditional::notModifiedSince('Sat, 31 Oct 2026 08:59:59 GMT', $time));
        $this->assertFalse(Conditional::notModifiedSince(null, $time));
    }

    /** @return iterable<string, array{0: string|null, 1: int, 2: array{0: int, 1: int}|string|null}> */
    public static function ranges(): iterable
    {
        yield 'absent' => [null, 10, null];
        yield 'first bytes' => ['bytes=0-4', 10, [0, 4]];
        yield 'open end' => ['bytes=7-', 10, [7, 9]];
        yield 'suffix' => ['bytes=-3', 10, [7, 9]];
        yield 'suffix longer than body' => ['bytes=-30', 10, [0, 9]];
        yield 'end clamped' => ['bytes=8-99', 10, [8, 9]];
        yield 'last byte' => ['bytes=9-9', 10, [9, 9]];
        yield 'start past end' => ['bytes=10-', 10, Conditional::UNSATISFIABLE];
        yield 'zero suffix' => ['bytes=-0', 10, Conditional::UNSATISFIABLE];
        yield 'empty body' => ['bytes=0-0', 0, Conditional::UNSATISFIABLE];
        yield 'empty body suffix' => ['bytes=-5', 0, Conditional::UNSATISFIABLE];
        yield 'reversed' => ['bytes=5-2', 10, null];
        yield 'two ranges' => ['bytes=0-1,4-5', 10, null];
        yield 'other unit' => ['lines=0-1', 10, null];
        yield 'no numbers' => ['bytes=-', 10, null];
        yield 'sixteen digits' => ['bytes=1234567890123456-', 10, null];
        yield 'negative' => ['bytes=-1-2', 10, null];
        yield 'too long' => ['bytes=0-'.str_repeat('0', 130), 10, null];
        yield 'spaces inside' => ['bytes=0 - 1', 10, null];
    }

    /** @param array{0: int, 1: int}|string|null $expected */
    #[DataProvider('ranges')]
    public function test_single_byte_ranges(?string $header, int $size, array|string|null $expected): void
    {
        $this->assertSame($expected, Conditional::range($header, $size));
    }

    public function test_if_range_and_if_none_match_compare_correctly(): void
    {
        $this->assertTrue(Conditional::rangeApplies(null, 'abc'));
        $this->assertTrue(Conditional::rangeApplies('"abc"', 'abc'));
        $this->assertFalse(Conditional::rangeApplies('W/"abc"', 'abc'));
        $this->assertFalse(Conditional::rangeApplies('"abc", "def"', 'abc'));
        $this->assertFalse(Conditional::rangeApplies('Sat, 31 Oct 2026 09:00:00 GMT', 'abc'));
        $this->assertTrue(Conditional::noneMatch('W/"abc"', 'abc'));
        $this->assertTrue(Conditional::noneMatch('*', 'abc'));
        $this->assertFalse(Conditional::noneMatch('"ab"', 'abc'));
        $this->assertFalse(Conditional::noneMatch('garbage', 'abc'));
        $this->assertSame('"abc"', Conditional::quote('abc'));
    }
}
