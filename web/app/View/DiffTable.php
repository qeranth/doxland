<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\Diff;
use App\Core\Data\DiffHunk;
use App\Core\Data\DiffLine;
use Illuminate\Support\HtmlString;

final class DiffTable
{
    public const SIGNS = ['eq' => ' ', 'del' => '-', 'ins' => '+'];

    public static function unified(Diff $diff): HtmlString
    {
        $html = '<table class="paste-diff" dir="ltr" data-user-content><tbody>';
        foreach ($diff->hunks as $hunk) {
            $html .= self::header($hunk);
            foreach ($hunk->lines as $line) {
                $html .= '<tr class="d-'.self::kind($line).'"><td class="dn">'.self::number($line->old).'</td><td class="dn">'.self::number($line->new).'</td><td class="ds">'.self::SIGNS[self::kind($line)].'</td><td class="dc">'.self::segments($line)."</td></tr>\n";
            }
        }

        return new HtmlString($html.'</tbody></table>');
    }

    public static function split(Diff $diff): HtmlString
    {
        $html = '<table class="paste-diff paste-diff-split" dir="ltr" data-user-content><colgroup><col class="c-num"><col><col class="c-num"><col></colgroup><tbody>';
        foreach ($diff->hunks as $hunk) {
            $html .= self::header($hunk);
            foreach (self::pairs($hunk->lines) as [$old, $new]) {
                $html .= '<tr class="d-row">'.self::side($old, 'del').self::side($new, 'ins')."</tr>\n";
            }
        }

        return new HtmlString($html.'</tbody></table>');
    }

    /**
     * @param  list<DiffLine>  $lines
     * @return list<array{0: ?DiffLine, 1: ?DiffLine}>
     */
    public static function pairs(array $lines): array
    {
        $rows = [];
        $deleted = [];
        $inserted = [];
        foreach ($lines as $line) {
            $kind = self::kind($line);
            if ($kind === 'eq' || ($kind === 'del' && $inserted !== [])) {
                $rows = [...$rows, ...self::paired($deleted, $inserted)];
                $deleted = [];
                $inserted = [];
            }
            if ($kind === 'eq') {
                $rows[] = [$line, $line];
            } elseif ($kind === 'del') {
                $deleted[] = $line;
            } else {
                $inserted[] = $line;
            }
        }

        return [...$rows, ...self::paired($deleted, $inserted)];
    }

    /**
     * @param  list<DiffLine>  $deleted
     * @param  list<DiffLine>  $inserted
     * @return list<array{0: ?DiffLine, 1: ?DiffLine}>
     */
    private static function paired(array $deleted, array $inserted): array
    {
        $rows = [];
        $count = max(count($deleted), count($inserted));
        for ($index = 0; $index < $count; $index++) {
            $rows[] = [$deleted[$index] ?? null, $inserted[$index] ?? null];
        }

        return $rows;
    }

    public static function hunkHeader(DiffHunk $hunk): string
    {
        return '@@ -'.max(0, $hunk->oldStart).','.max(0, $hunk->oldCount).' +'.max(0, $hunk->newStart).','.max(0, $hunk->newCount).' @@';
    }

    private static function header(DiffHunk $hunk): string
    {
        return '<tr class="d-hunk"><td colspan="4">'.CodeTable::escape(self::hunkHeader($hunk))."</td></tr>\n";
    }

    private static function side(?DiffLine $line, string $changed): string
    {
        if ($line === null) {
            return '<td class="dn d-none"></td><td class="dc d-none"></td>';
        }
        $kind = self::kind($line);
        $number = $changed === 'del' ? $line->old : $line->new;

        return '<td class="dn">'.self::number($number).'</td><td class="dc'.($kind === 'eq' ? '' : ' d-'.$kind).'">'.self::segments($line).'</td>';
    }

    private static function kind(DiffLine $line): string
    {
        return array_key_exists($line->kind, self::SIGNS) ? $line->kind : 'eq';
    }

    private static function number(?int $number): string
    {
        return $number === null || $number < 1 ? '' : (string) $number;
    }

    private static function segments(DiffLine $line): string
    {
        $whole = count($line->segments) === 1 ? ' class="d-whole"' : '';
        $html = '';
        foreach ($line->segments as [$class, $text]) {
            $inner = CodeTable::text($text);
            $html .= match ($class) {
                'd' => '<del'.$whole.'>'.$inner.'</del>',
                'a' => '<ins'.$whole.'>'.$inner.'</ins>',
                default => $inner,
            };
        }

        return $line->cut ? $html.'<span class="d-cut">…</span>' : $html;
    }
}
