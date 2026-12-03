<?php

declare(strict_types=1);

namespace Tests\Unit\I18n;

use App\Core\MisconfiguredService;
use App\Support\I18n\AcceptLanguage;
use App\Support\I18n\Locales;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class LocalesTest extends TestCase
{
    private static function registry(): Locales
    {
        return Registry::locales();
    }

    public function test_the_registry_holds_the_27_locales_with_their_direction(): void
    {
        $locales = self::registry();
        $this->assertSame(
            ['ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it', 'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN'],
            $locales->codes(),
        );
        $rtl = array_keys(array_filter($locales->all(), static fn ($locale): bool => $locale->isRtl()));
        $this->assertSame(['ar', 'fa', 'ur'], $rtl);
        $this->assertSame('en', $locales->fallback()->code);
        $this->assertSame('pt-BR', $locales->get('pt-BR')->lang);
        $this->assertSame('en', $locales->get('xx')->code);
        $this->assertNull($locales->find('EN'));
        $this->assertNull($locales->find(['en']));
        $this->assertNull($locales->find(null));
    }

    /** @return iterable<string, array{string|null, string|null}> */
    public static function headers(): iterable
    {
        yield 'turkish first' => ['tr-TR,tr;q=0.9,en;q=0.8', 'tr'];
        yield 'quality wins over order' => ['en;q=0.4, de;q=0.6', 'de'];
        yield 'order breaks ties' => ['fr, de', 'fr'];
        yield 'region falls back to the language' => ['es-MX', 'es'];
        yield 'portuguese maps to brazil' => ['pt', 'pt-BR'];
        yield 'european portuguese maps to brazil' => ['pt-PT', 'pt-BR'];
        yield 'brazil exactly' => ['pt-br', 'pt-BR'];
        yield 'tagalog maps to filipino' => ['tl-PH', 'fil'];
        yield 'filipino' => ['fil', 'fil'];
        yield 'plain chinese' => ['zh', 'zh-CN'];
        yield 'simplified script' => ['zh-Hans', 'zh-CN'];
        yield 'simplified in hong kong' => ['zh-Hans-HK', 'zh-CN'];
        yield 'singapore' => ['zh-SG', 'zh-CN'];
        yield 'taiwan never maps to simplified' => ['zh-TW', null];
        yield 'traditional script never maps' => ['zh-Hant', null];
        yield 'traditional in china never maps' => ['zh-Hant-CN', null];
        yield 'hong kong never maps' => ['zh-HK', null];
        yield 'macau never maps' => ['zh-MO', null];
        yield 'taiwan then english' => ['zh-TW, en;q=0.5', 'en'];
        yield 'legacy indonesian' => ['in', 'id'];
        yield 'moldavian' => ['mo', 'ro'];
        yield 'arabic region' => ['ar-EG', 'ar'];
        yield 'unsupported only' => ['he, sv', null];
        yield 'zero quality is refused' => ['tr;q=0', null];
        yield 'wildcard is ignored' => ['*', null];
        yield 'empty' => ['', null];
        yield 'missing' => [null, null];
        yield 'garbage entries are skipped' => ['<script>, ;q=1, de', 'de'];
        yield 'overlong header' => [str_repeat('de,', 400), null];
        yield 'non ascii header' => ["d\u{00e9}, de", null];
        yield 'bad quality is skipped' => ['de;q=2, fr', 'fr'];
    }

    #[DataProvider('headers')]
    public function test_accept_language_negotiation(?string $header, ?string $expected): void
    {
        $this->assertSame($expected, self::registry()->negotiate($header)?->code);
    }

    public function test_accept_language_parsing_is_bounded(): void
    {
        $header = implode(',', array_map(static fn (int $i): string => 'x'.chr(97 + $i % 26).';q=0.'.($i % 9 + 1), range(0, 60)));
        $this->assertLessThanOrEqual(AcceptLanguage::MAX_ENTRIES, count(AcceptLanguage::parse($header)));
        $this->assertSame(['de', 'en'], AcceptLanguage::parse('de;q=0.900, en;q=0.9, de'));
        $this->assertSame([], AcceptLanguage::parse('a-b-c-d-e-f-g-h-i'));
    }

    /** @return iterable<string, array{mixed, mixed}> */
    public static function brokenRegistries(): iterable
    {
        $good = ['native' => 'english', 'dir' => 'ltr', 'lang' => 'en', 'aliases' => ['en'], 'exclude' => [], 'plurals' => ['one', 'other']];
        yield 'empty' => [[], 'en'];
        yield 'not an array' => ['en', 'en'];
        yield 'unknown fallback' => [['en' => $good], 'de'];
        yield 'bad code' => [['EN' => $good], 'EN'];
        yield 'bad direction' => [['en' => ['dir' => 'up'] + $good], 'en'];
        yield 'markup in the native name' => [['en' => ['native' => '<b>en</b>'] + $good], 'en'];
        yield 'unknown plural category' => [['en' => ['plurals' => ['one', 'lots']] + $good], 'en'];
        yield 'plural categories out of order' => [['en' => ['plurals' => ['other', 'one']] + $good], 'en'];
        yield 'alias claimed twice' => [['en' => $good, 'de' => ['aliases' => ['en']] + $good], 'en'];
        yield 'no aliases' => [['en' => ['aliases' => []] + $good], 'en'];
        yield 'malformed alias' => [['en' => ['aliases' => ['e n']] + $good], 'en'];
    }

    #[DataProvider('brokenRegistries')]
    public function test_a_broken_registry_fails_closed(mixed $locales, mixed $fallback): void
    {
        $this->expectException(MisconfiguredService::class);
        Locales::fromConfig($locales, $fallback);
    }
}
