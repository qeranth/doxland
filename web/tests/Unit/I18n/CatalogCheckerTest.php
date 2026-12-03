<?php

declare(strict_types=1);

namespace Tests\Unit\I18n;

use App\Support\I18n\CatalogChecker;
use App\Support\I18n\Locales;
use App\Support\I18n\PluralSelector;
use PHPUnit\Framework\TestCase;

final class CatalogCheckerTest extends TestCase
{
    private string $root;

    private Locales $locales;

    protected function setUp(): void
    {
        parent::setUp();
        $this->locales = Registry::locales();
        $this->root = sys_get_temp_dir().'/doxland-i18n-'.bin2hex(random_bytes(8));
        mkdir($this->root, 0700);
        $this->write('en', 'common', ['nav' => ['home' => 'home'], 'pastes' => ':count paste|:count pastes', 'hello' => 'hello :name']);
    }

    protected function tearDown(): void
    {
        foreach (glob($this->root.'/*/*') ?: [] as $file) {
            unlink($file);
        }
        foreach (glob($this->root.'/*') ?: [] as $dir) {
            is_dir($dir) ? rmdir($dir) : unlink($dir);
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

    /**
     * @param  list<string>  $codes
     * @param  list<string>  $html
     * @return list<string>
     */
    private function check(array $codes, bool $strict = false, array $html = []): array
    {
        return (new CatalogChecker($this->locales, new PluralSelector($this->locales), $html))->check($this->root, $codes, $strict);
    }

    public function test_a_complete_catalog_passes(): void
    {
        $this->write('tr', 'common', ['nav' => ['home' => 'ana sayfa'], 'pastes' => ':count paste|:count paste', 'hello' => 'merhaba :name']);
        $this->write('ru', 'common', ['nav' => ['home' => 'главная'], 'pastes' => ':count паста|:count пасты|:count паст', 'hello' => 'привет, :name']);
        $this->write('ja', 'common', ['nav' => ['home' => 'ホーム'], 'pastes' => ':count 件', 'hello' => ':name さん']);
        $this->assertSame([], $this->check(['en', 'tr', 'ru', 'ja']));
    }

    public function test_missing_extra_and_empty_keys_are_reported(): void
    {
        $this->write('tr', 'common', ['nav' => ['home' => ' '], 'pastes' => ':count paste|:count paste', 'extra' => 'x']);
        $issues = $this->check(['tr']);
        $this->assertContains('tr/common.php: hello: missing', $issues);
        $this->assertContains('tr/common.php: extra: not in en', $issues);
        $this->assertContains('tr/common.php: nav.home: empty value', $issues);
    }

    public function test_placeholders_plurals_markup_and_bidi_controls_are_checked(): void
    {
        $this->write('ru', 'common', ['nav' => ['home' => '<b>дом</b>'], 'pastes' => ':count паста|:count пасты', 'hello' => "привет \u{202E}:who"]);
        $issues = $this->check(['ru']);
        $this->assertContains('ru/common.php: nav.home: contains html', $issues);
        $this->assertContains('ru/common.php: pastes: needs 3 plural forms (one|few|many), has 2', $issues);
        $this->assertContains('ru/common.php: hello: contains control, bidi embedding or isolate characters', $issues);
        $this->assertContains('ru/common.php: hello: placeholders differ: expected [:name], found [:who]', $issues);
        $this->assertSame([], array_values(array_filter(
            $this->check(['ru'], false, ['nav.home']),
            static fn (string $issue): bool => str_contains($issue, 'nav.home'),
        )));
    }

    public function test_conditions_stray_pipes_and_wrong_types_are_refused(): void
    {
        $this->write('tr', 'common', ['nav' => ['home' => 'a|b'], 'pastes' => '{0} yok|[1,*] :count paste', 'hello' => ['merhaba :name']]);
        $issues = $this->check(['tr']);
        $this->assertContains('tr/common.php: nav.home: contains "|" but the source is not a plural message', $issues);
        $this->assertContains('tr/common.php: pastes: plural form 1 uses a count condition; forms follow the registry order instead', $issues);
        $this->assertContains('tr/common.php: hello.0: not in en', $issues);
        $this->assertContains('tr/common.php: hello: missing', $issues);
    }

    public function test_missing_groups_directories_and_stray_files_are_reported(): void
    {
        $this->write('tr', 'other', ['x' => 'y']);
        file_put_contents($this->root.'/tr/notes.txt', 'x');
        mkdir($this->root.'/xx', 0700);
        $issues = $this->check(['tr', 'de', 'qq'], true);
        $this->assertContains('tr/common.php: group missing', $issues);
        $this->assertContains('tr/other.php: group does not exist in en', $issues);
        $this->assertContains('tr/notes.txt: not a lang group file', $issues);
        $this->assertContains('de: lang directory missing', $issues);
        $this->assertContains('qq: not in the locale registry', $issues);
        $this->assertContains('lang/xx: not a registered locale', $issues);
    }

    public function test_a_broken_group_file_is_reported_not_fatal(): void
    {
        mkdir($this->root.'/tr', 0700);
        file_put_contents($this->root.'/tr/common.php', "<?php\n\nreturn 'not an array';\n");
        $this->assertContains('tr/common.php: does not return an array', $this->check(['tr']));
        file_put_contents($this->root.'/tr/common.php', "<?php\n\nthrow new \\RuntimeException('boom');\n");
        $this->assertContains('tr/common.php: cannot be loaded (RuntimeException)', $this->check(['tr']));
    }

    public function test_the_source_locale_itself_is_validated(): void
    {
        $this->write('en', 'common', ['nav' => ['home' => ''], 'pastes' => ':count paste', 'hello' => 'hi']);
        $issues = $this->check(['en']);
        $this->assertContains('en/common.php: nav.home: empty value', $issues);
    }
}
