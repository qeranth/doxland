<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Support\I18n\CatalogChecker;
use App\Support\I18n\Locales;
use App\Support\I18n\PluralSelector;
use Illuminate\Console\Command;

final class I18nCheck extends Command
{
    public const MAX_REPORTED = 200;

    protected $signature = 'doxland:i18n-check {--source-only : check only the source locales (en and tr) until every translation exists}';

    protected $description = 'Check every lang group of every registered locale for missing keys, placeholders, plural forms and markup';

    public function handle(Locales $locales): int
    {
        $sourceOnly = (bool) $this->option('source-only');
        $codes = $sourceOnly ? $this->sourceLocales() : $locales->codes();
        if ($codes === null) {
            $this->error('doxland.source_locales is malformed');

            return self::FAILURE;
        }
        $checker = new CatalogChecker($locales, new PluralSelector($locales), $this->htmlKeys());
        $issues = $checker->check(lang_path(), $codes, ! $sourceOnly);
        foreach (array_slice($issues, 0, self::MAX_REPORTED) as $issue) {
            $this->line(self::printable($issue));
        }
        if (count($issues) > self::MAX_REPORTED) {
            $this->line('... '.(count($issues) - self::MAX_REPORTED).' more');
        }
        if ($issues !== []) {
            $this->error(count($issues).' i18n issue(s) in '.count($codes).' locale(s)');

            return self::FAILURE;
        }
        $this->info('i18n ok: '.count($codes).' locale(s)'.($sourceOnly ? ' (source only)' : ''));

        return self::SUCCESS;
    }

    /** @return list<string>|null */
    private function sourceLocales(): ?array
    {
        $codes = config('doxland.source_locales');
        if (! is_array($codes) || ! array_is_list($codes) || $codes === []) {
            return null;
        }
        $valid = [];
        foreach ($codes as $code) {
            if (! is_string($code)) {
                return null;
            }
            $valid[] = $code;
        }

        return $valid;
    }

    /** @return list<string> */
    private function htmlKeys(): array
    {
        $keys = config('doxland.i18n_html_keys');

        return is_array($keys) ? array_values(array_filter($keys, is_string(...))) : [];
    }

    private static function printable(string $text): string
    {
        return preg_replace('/[\p{Cc}\p{Cf}]/u', '?', $text) ?? '?';
    }
}
