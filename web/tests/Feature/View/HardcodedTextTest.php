<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use RecursiveDirectoryIterator;
use RecursiveIteratorIterator;
use SplFileInfo;
use Tests\TestCase;

final class HardcodedTextTest extends TestCase
{
    private const ALLOWED_WORDS = ['doxland'];

    private const TEXT_ATTRIBUTES = ['aria-label', 'title', 'placeholder', 'alt', 'data-confirm', 'value', 'label'];

    public function test_owned_views_take_every_visible_string_from_lang_files(): void
    {
        $files = $this->ownedViews();
        $this->assertGreaterThan(40, count($files));
        $problems = [];
        foreach ($files as $path) {
            $source = file_get_contents($path);
            $this->assertIsString($source);
            foreach ($this->visibleWords($source) as $word) {
                $problems[] = $this->relative($path).': text "'.$word.'"';
            }
            foreach ($this->literalAttributes($source) as $attribute) {
                $problems[] = $this->relative($path).': attribute '.$attribute;
            }
        }
        $this->assertSame([], $problems);
    }

    public function test_the_scanner_finds_hard_coded_text(): void
    {
        $this->assertSame(['hello', 'world'], $this->visibleWords("<p>hello {{ \$x }} world</p>\n@if (\$a)\n<b>[ {{ __('x') }} ]</b>\n@endif"));
        $this->assertSame([], $this->visibleWords("@foreach ([['GET', '/api/v1/health'], ['POST', '/x']] as [\$m, \$p])\n<td>{{ \$m }}</td>\n@endforeach\n<pre class=\"sample\" dir=\"ltr\">curl -sS</pre>\n<code>DOXLAND_URL</code>\n<code dir=\"ltr\">DOXLAND_API_KEY</code>"));
        $this->assertSame(['placeholder="type here"'], $this->literalAttributes('<input placeholder="type here" title="{{ $t }}" value="{{ $v }}" aria-label="dlt_...">'));
    }

    /** @return list<string> */
    private function ownedViews(): array
    {
        $root = resource_path('views');
        $files = [];
        $iterator = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root, RecursiveDirectoryIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            if (! $file instanceof SplFileInfo || ! str_ends_with($file->getFilename(), '.blade.php')) {
                continue;
            }
            $relative = $this->relative($file->getPathname());
            if (str_starts_with($relative, 'account/') || str_starts_with($relative, 'admin/')) {
                continue;
            }
            $files[] = $file->getPathname();
        }
        sort($files);

        return $files;
    }

    private function relative(string $path): string
    {
        return mb_substr($path, mb_strlen(resource_path('views')) + 1);
    }

    /** @return list<string> */
    private function visibleWords(string $source): array
    {
        $text = preg_replace('/\{\{--.*?--\}\}/s', ' ', $source) ?? '';
        $text = preg_replace('/@php\b.*?@endphp/s', ' ', $text) ?? '';
        $text = preg_replace('/\{\{.*?\}\}|\{!!.*?!!\}/s', ' ', $text) ?? '';
        $text = $this->dropDirectives($text);
        $text = preg_replace('#<pre class="(?:sample|banner|err)[^"]*"[^>]*>.*?</pre>|<code(?: dir="ltr")?>.*?</code>|<script\b.*?</script>#s', ' ', $text) ?? '';
        $text = preg_replace('/<(?:[^>"\']|"[^"]*"|\'[^\']*\')*>/s', ' ', $text) ?? '';
        $text = preg_replace('#(?<![\p{L}\p{N}])/[\w./{}?=&-]+#u', ' ', $text) ?? '';
        $text = preg_replace('/&[a-z]+;|&#[0-9]+;/i', ' ', $text) ?? '';
        preg_match_all('/\p{L}{2,}/u', $text, $matches);

        return array_values(array_filter($matches[0], static fn (string $word): bool => ! in_array($word, self::ALLOWED_WORDS, true)));
    }

    /** @return list<string> */
    private function literalAttributes(string $source): array
    {
        $found = [];
        $names = implode('|', array_map(static fn (string $name): string => preg_quote($name, '/'), self::TEXT_ATTRIBUTES));
        preg_match_all('/\s('.$names.')="([^"]*)"/', $source, $matches, PREG_SET_ORDER);
        foreach ($matches as [, $name, $value]) {
            $stripped = preg_replace('/\{\{.*?\}\}/s', '', $value) ?? '';
            if (preg_match('/\p{L}{2,}\s+\p{L}{2,}/u', $stripped) === 1 || ($name !== 'value' && preg_match('/\A\p{L}{3,}\z/u', $stripped) === 1)) {
                $found[] = $name.'="'.$value.'"';
            }
        }

        return $found;
    }

    private function dropDirectives(string $text): string
    {
        $out = '';
        $length = mb_strlen($text, '8bit');
        $offset = 0;
        while ($offset < $length) {
            if (preg_match('/@[a-zA-Z]+[ \t]*/A', $text, $match, 0, $offset) !== 1 || ($offset > 0 && preg_match('/[\w.]/', $text[$offset - 1]) === 1)) {
                $out .= $text[$offset];
                $offset++;

                continue;
            }
            $offset += mb_strlen($match[0], '8bit');
            if ($offset < $length && $text[$offset] === '(') {
                $offset = $this->skipParentheses($text, $offset);
            }
            $out .= ' ';
        }

        return $out;
    }

    private function skipParentheses(string $text, int $offset): int
    {
        $depth = 0;
        $quote = null;
        $length = mb_strlen($text, '8bit');
        for (; $offset < $length; $offset++) {
            $char = $text[$offset];
            if ($quote !== null) {
                if ($char === '\\') {
                    $offset++;
                } elseif ($char === $quote) {
                    $quote = null;
                }

                continue;
            }
            if ($char === '\'' || $char === '"') {
                $quote = $char;
            } elseif ($char === '(') {
                $depth++;
            } elseif ($char === ')' && --$depth === 0) {
                return $offset + 1;
            }
        }

        return $length;
    }
}
