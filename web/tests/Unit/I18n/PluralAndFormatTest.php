<?php

declare(strict_types=1);

namespace Tests\Unit\I18n;

use App\Support\I18n\Formatter;
use App\Support\I18n\PluralSelector;
use DateTimeImmutable;
use DateTimeZone;
use PHPUnit\Framework\TestCase;

final class PluralAndFormatTest extends TestCase
{
    private static function selector(): PluralSelector
    {
        return new PluralSelector(Registry::locales());
    }

    public function test_plural_forms_follow_the_cldr_categories_of_each_locale(): void
    {
        $selector = self::selector();
        $this->assertSame(':count paste', $selector->choose(':count paste|:count pastes', 1, 'en'));
        $this->assertSame(':count pastes', $selector->choose(':count paste|:count pastes', 0, 'en'));
        $this->assertSame('b', $selector->choose('a|b|c', 2, 'ru'));
        $this->assertSame('c', $selector->choose('a|b|c', 5, 'ru'));
        $this->assertSame('a', $selector->choose('a|b|c', 21, 'ru'));
        $this->assertSame('c', $selector->choose('a|b|c', 0, 'pl'));
        $this->assertSame('b', $selector->choose('a|b|c', 1000000, 'es'));
        $this->assertSame('c', $selector->choose('a|b|c', 2, 'es'));
        $this->assertSame('z', $selector->choose('z|o|t|f|m|x', 0, 'ar'));
        $this->assertSame('t', $selector->choose('z|o|t|f|m|x', 2, 'ar'));
        $this->assertSame('m', $selector->choose('z|o|t|f|m|x', 11, 'ar'));
        $this->assertSame('x', $selector->choose('z|o|t|f|m|x', 100, 'ar'));
        $this->assertSame('only', $selector->choose('only', 7, 'ja'));
        $this->assertSame('a', $selector->choose('a|b', 1, 'tr'));
        $this->assertSame('b', $selector->choose('a|b', 2, 'tr'));
        $this->assertSame('other', $selector->category('en', INF));
        $this->assertSame('one', $selector->category('pt-BR', 0));
    }

    public function test_numbers_and_dates_use_the_locale(): void
    {
        $this->assertSame('48,213', Formatter::number(48213, 'en'));
        $this->assertSame('48.213', Formatter::number(48213, 'tr'));
        $this->assertSame('۴۸٬۲۱۳', Formatter::number(48213, 'fa'));
        $this->assertSame('1.3', Formatter::decimal(1.25, 'en', 1));
        $this->assertSame('1,3', Formatter::decimal(1.25, 'de', 1));
        $this->assertSame('1.0', Formatter::decimal(1.0, 'en', 1));
        $this->assertSame('0', Formatter::decimal(NAN, 'en', 0));
        $time = new DateTimeImmutable('2026-10-31 08:58:00', new DateTimeZone('UTC'));
        $this->assertSame('2026-10-31 08:58', Formatter::stamp($time, 'en'));
        $this->assertSame('2026-10-31 08:58', Formatter::stamp($time, 'th'));
        $this->assertSame('۲۰۲۶-۱۰-۳۱ ۰۸:۵۸', Formatter::stamp($time, 'fa'));
        $this->assertSame('Oct 31', Formatter::compactDate($time, 'en'));
        $this->assertSame('31 Eki', Formatter::compactDate($time, 'tr'));
        $this->assertSame('10月31日', Formatter::compactDate($time, 'ja'));
    }
}
