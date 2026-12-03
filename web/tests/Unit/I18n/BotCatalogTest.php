<?php

declare(strict_types=1);

namespace Tests\Unit\I18n;

use App\Support\I18n\BotCatalog;
use App\Support\I18n\CatalogChecker;
use App\Support\I18n\Locales;
use App\Support\I18n\PluralSelector;
use PHPUnit\Framework\TestCase;

final class BotCatalogTest extends TestCase
{
    private string $root;

    private Locales $locales;

    protected function setUp(): void
    {
        parent::setUp();
        $this->locales = Registry::locales();
        $this->root = sys_get_temp_dir().'/doxland-bot-'.bin2hex(random_bytes(8));
        mkdir($this->root, 0700);
        $this->write('en', 'bot', [
            'start' => ['welcome' => "doxland bot.\n/help lists every command."],
            'link' => ['done' => 'linked to :username.'],
            'help' => '/link · /status',
        ]);
        $this->write('en', 'public', ['kinds' => ['text' => 'text', 'art' => 'ascii art'], 'other' => 'ignored']);
    }

    protected function tearDown(): void
    {
        foreach (glob($this->root.'/*/*') ?: [] as $file) {
            unlink($file);
        }
        foreach (glob($this->root.'/*') ?: [] as $dir) {
            rmdir($dir);
        }
        rmdir($this->root);
        parent::tearDown();
    }

    /** @param array<mixed> $lines */
    private function write(string $locale, string $group, array $lines): void
    {
        if (! is_dir($this->root.'/'.$locale)) {
            mkdir($this->root.'/'.$locale, 0700);
        }
        file_put_contents($this->root.'/'.$locale.'/'.$group.'.php', "<?php\n\nreturn ".var_export($lines, true).";\n");
    }

    public function test_the_catalogue_is_canonical_sorted_and_fills_missing_locales_with_english(): void
    {
        $this->write('tr', 'bot', [
            'start' => ['welcome' => "doxland botu.\n/help tüm komutları listeler."],
            'link' => ['done' => ':username hesabına bağlandı.'],
            'help' => '/link · /status',
        ]);
        $this->write('tr', 'public', ['kinds' => ['text' => 'metin', 'art' => 'ascii sanatı']]);
        $result = (new BotCatalog($this->locales))->build($this->root);
        $this->assertSame([], $result->issues);
        $this->assertNotNull($result->document);
        $document = $result->document;

        $this->assertSame($this->locales->codes(), array_values(array_filter($this->locales->codes(), static fn (string $code): bool => isset($document['locales'][$code]))));
        $this->assertCount(27, $document['locales']);
        $this->assertNotContains('en', $document['fallback']);
        $this->assertNotContains('tr', $document['fallback']);
        $this->assertContains('ar', $document['fallback']);
        $this->assertCount(25, $document['fallback']);
        $this->assertSame([
            'bot.help' => '/link · /status',
            'bot.link.done' => ':username hesabına bağlandı.',
            'bot.start.welcome' => "doxland botu.\n/help tüm komutları listeler.",
            'public.kinds.art' => 'ascii sanatı',
            'public.kinds.text' => 'metin',
        ], $document['locales']['tr']);
        $this->assertSame($document['locales']['en'], $document['locales']['ja']);
        $this->assertSame('العربية', $document['native']['ar']);
        $this->assertSame('english', $document['native']['en']);

        $json = BotCatalog::encode($document);
        $this->assertStringStartsWith('{"fallback":["ar","bn",', $json);
        $this->assertStringContainsString('"locales":{"ar":{"bot.help":"/link · /status","bot.link.done":"linked to :username."', $json);
        $this->assertStringContainsString('"pt-BR":', $json);
        $this->assertStringEndsWith(',"v":1}', $json);
        $this->assertSame(json_encode(json_decode($json, true, 16, JSON_THROW_ON_ERROR), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), $json);
        $this->assertStringNotContainsString("\n", $json);
        $again = (new BotCatalog($this->locales))->build($this->root)->document;
        $this->assertNotNull($again);
        $this->assertSame($json, BotCatalog::encode($again));
        $positions = [];
        foreach (array_keys($document['locales']) as $code) {
            $positions[] = $code;
        }
        $sorted = $positions;
        sort($sorted, SORT_STRING);
        $this->assertSame($sorted, $positions);
    }

    public function test_a_partly_translated_locale_takes_english_for_the_missing_keys_and_is_listed(): void
    {
        $this->write('de', 'bot', ['help' => '/link · /status']);
        $result = (new BotCatalog($this->locales))->build($this->root);
        $this->assertSame([], $result->issues);
        $this->assertNotNull($result->document);
        $this->assertContains('de', $result->document['fallback']);
        $this->assertSame('linked to :username.', $result->document['locales']['de']['bot.link.done']);
    }

    public function test_malformed_values_refuse_the_export(): void
    {
        $this->write('tr', 'bot', [
            'start' => ['welcome' => "a\x01b"],
            'link' => ['done' => 'bağlandı.'],
            'help' => 'one|two',
            'extra' => 'not in english',
        ]);
        $this->write('fr', 'bot', ['help' => str_repeat('x', BotCatalog::MAX_VALUE_BYTES + 1)]);
        $this->write('de', 'bot', ['help' => ' ']);
        $result = (new BotCatalog($this->locales))->build($this->root);
        $this->assertNull($result->document);
        $joined = implode("\n", $result->issues);
        $this->assertStringContainsString('tr: bot.start.welcome: contains a control character', $joined);
        $this->assertStringContainsString('tr: bot.link.done: placeholders differ', $joined);
        $this->assertStringContainsString('tr: bot.help: contains "|"', $joined);
        $this->assertStringContainsString('tr: bot.extra: not in en', $joined);
        $this->assertStringContainsString('fr: bot.help: longer than 4096 bytes', $joined);
        $this->assertStringContainsString('de: bot.help: empty value', $joined);
    }

    public function test_the_source_locale_needs_bot_messages_and_valid_values(): void
    {
        unlink($this->root.'/en/bot.php');
        $result = (new BotCatalog($this->locales))->build($this->root);
        $this->assertNull($result->document);
        $this->assertStringContainsString('the source locale has no bot messages', implode("\n", $result->issues));

        $this->write('en', 'bot', ['help' => "a\rb", 'bad key' => 'x', 'number' => 3]);
        $issues = implode("\n", (new BotCatalog($this->locales))->build($this->root)->issues);
        $this->assertStringContainsString('en: bot.help: contains a control character', $issues);
        $this->assertStringContainsString('invalid key segment', $issues);
        $this->assertStringContainsString('bot.number: not a string', $issues);
    }

    public function test_the_i18n_check_refuses_pipes_and_overlong_bot_values_and_unknown_groups(): void
    {
        $this->write('en', 'bot', ['help' => 'one|two', 'long' => str_repeat('y', BotCatalog::MAX_VALUE_BYTES + 1)]);
        $this->write('en', 'stray', ['a' => 'b']);
        $issues = implode("\n", (new CatalogChecker($this->locales, new PluralSelector($this->locales), []))->check($this->root, ['en'], false));
        $this->assertStringContainsString('en/bot.php: help: contains "|": bot messages have no plural forms', $issues);
        $this->assertStringContainsString('en/bot.php: long: longer than 4096 bytes, the bot message limit', $issues);
        $this->assertStringContainsString('en/stray.php: not a registered lang group', $issues);
        $this->assertStringNotContainsString('en/public.php', $issues);
    }
}
