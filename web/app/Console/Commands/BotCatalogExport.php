<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Support\I18n\BotCatalog;
use App\Support\I18n\Locales;
use Illuminate\Console\Command;

final class BotCatalogExport extends Command
{
    public const MAX_REPORTED = 200;

    protected $signature = 'doxland:bot-catalog {--out= : the file to write the canonical JSON catalogue to}';

    protected $description = 'Export the bot lang group of every locale with the paste kind labels and native locale names for the Telegram bot';

    public function handle(Locales $locales): int
    {
        $out = $this->option('out');
        if (! is_string($out) || $out === '' || str_contains($out, "\0") || mb_strlen($out, '8bit') > 1024) {
            $this->error('--out=PATH is required');

            return self::FAILURE;
        }
        $result = (new BotCatalog($locales))->build(lang_path());
        if ($result->document === null) {
            foreach (array_slice($result->issues, 0, self::MAX_REPORTED) as $issue) {
                $this->line(self::printable($issue));
            }
            $this->error(count($result->issues).' issue(s); nothing was written');

            return self::FAILURE;
        }
        $json = BotCatalog::encode($result->document);
        $path = str_starts_with($out, '/') ? $out : getcwd().'/'.$out;
        $directory = dirname($path);
        if (! is_dir($directory) || is_link($path) || is_dir($path)) {
            $this->error('the output directory does not exist or the path is not a regular file');

            return self::FAILURE;
        }
        $temporary = $directory.'/.'.basename($path).'.'.bin2hex(random_bytes(8)).'.tmp';
        if (@file_put_contents($temporary, $json, LOCK_EX) !== mb_strlen($json, '8bit') || ! @chmod($temporary, 0644) || ! @rename($temporary, $path)) {
            @unlink($temporary);
            $this->error('the catalogue could not be written');

            return self::FAILURE;
        }
        $document = $result->document;
        $keys = count($document['locales'][$locales->fallback()->code] ?? []);
        $this->info('bot catalogue: '.count($document['locales']).' locale(s), '.$keys.' key(s), '.count($document['fallback']).' fallback locale(s)');

        return self::SUCCESS;
    }

    private static function printable(string $text): string
    {
        return preg_replace('/[\p{Cc}\p{Cf}]/u', '?', $text) ?? '?';
    }
}
