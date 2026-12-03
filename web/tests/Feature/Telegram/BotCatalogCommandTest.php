<?php

declare(strict_types=1);

namespace Tests\Feature\Telegram;

use Illuminate\Testing\PendingCommand;
use Tests\TestCase;

final class BotCatalogCommandTest extends TestCase
{
    private string $root;

    protected function setUp(): void
    {
        parent::setUp();
        $this->root = sys_get_temp_dir().'/doxland-botcmd-'.bin2hex(random_bytes(8));
        mkdir($this->root.'/lang/en', 0700, true);
        mkdir($this->root.'/out', 0700);
        file_put_contents($this->root.'/lang/en/bot.php', "<?php\n\nreturn ".var_export(['help' => '/link · /status', 'link' => ['done' => 'linked to :username.']], true).";\n");
        file_put_contents($this->root.'/lang/en/public.php', "<?php\n\nreturn ".var_export(['kinds' => ['text' => 'text']], true).";\n");
        $this->app->useLangPath($this->root.'/lang');
    }

    protected function tearDown(): void
    {
        foreach ([...glob($this->root.'/lang/*/*') ?: [], ...glob($this->root.'/out/*') ?: [], ...glob($this->root.'/out/.*.tmp') ?: []] as $file) {
            unlink($file);
        }
        foreach ([...glob($this->root.'/lang/*') ?: [], $this->root.'/lang', $this->root.'/out', $this->root] as $dir) {
            rmdir($dir);
        }
        parent::tearDown();
    }

    /** @param array<string, mixed> $parameters */
    private function command(string $command, array $parameters = []): PendingCommand
    {
        $pending = $this->artisan($command, $parameters);
        if (! $pending instanceof PendingCommand) {
            $this->fail('the command did not return a pending command');
        }

        return $pending;
    }

    public function test_it_writes_the_same_canonical_bytes_every_time(): void
    {
        $path = $this->root.'/out/catalog.json';
        $this->command('doxland:bot-catalog', ['--out' => $path])->assertSuccessful()->expectsOutputToContain('27 locale(s), 3 key(s), 26 fallback locale(s)');
        $first = file_get_contents($path);
        $this->assertIsString($first);
        $this->command('doxland:bot-catalog', ['--out' => $path])->assertSuccessful();
        $this->assertSame($first, file_get_contents($path));
        $decoded = json_decode($first, true, 16, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $this->assertSame(['fallback', 'locales', 'native', 'v'], array_keys($decoded));
        $this->assertSame(1, $decoded['v']);
        $locales = $decoded['locales'] ?? null;
        $this->assertIsArray($locales);
        $this->assertSame(['bot.help' => '/link · /status', 'bot.link.done' => 'linked to :username.', 'public.kinds.text' => 'text'], $locales['en'] ?? null);
        $this->assertSame([$path], glob($this->root.'/out/*'));
        $this->assertSame([], glob($this->root.'/out/.*.tmp'));
        $this->assertSame('0644', mb_substr(sprintf('%o', fileperms($path)), -4));
    }

    public function test_it_needs_an_output_path_and_writes_nothing_on_issues(): void
    {
        $this->command('doxland:bot-catalog')->assertFailed();
        $this->command('doxland:bot-catalog', ['--out' => $this->root.'/missing/catalog.json'])->assertFailed();
        $this->command('doxland:bot-catalog', ['--out' => $this->root.'/out'])->assertFailed();
        file_put_contents($this->root.'/lang/en/bot.php', "<?php\n\nreturn ['help' => 'a|b'];\n");
        $this->command('doxland:bot-catalog', ['--out' => $this->root.'/out/catalog.json'])
            ->expectsOutputToContain('en: bot.help: contains "|"')
            ->assertFailed();
        $this->assertSame([], glob($this->root.'/out/*'));
    }
}
