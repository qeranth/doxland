<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Support\HtmlString;

final class Mentions
{
    public const PATTERN = '/(?<![A-Za-z0-9_@])@([A-Za-z0-9_]{3,24})(?![A-Za-z0-9_])/';

    public const MAX_NAMES = 64;

    /** @param list<string> $names */
    public static function html(string $body, array $names): HtmlString
    {
        $known = [];
        foreach (array_slice($names, 0, self::MAX_NAMES) as $name) {
            if (is_string($name) && preg_match('/\A[a-z0-9_]{3,24}\z/', $name) === 1) {
                $known[$name] = true;
            }
        }
        if ($known === [] || preg_match_all(self::PATTERN, $body, $matches, PREG_OFFSET_CAPTURE) === 0) {
            return new HtmlString(e($body));
        }
        $html = '';
        $offset = 0;
        foreach ($matches[0] as $index => [$whole, $start]) {
            $name = mb_strtolower($matches[1][$index][0]);
            if (! isset($known[$name])) {
                continue;
            }
            $html .= e(mb_substr($body, $offset, $start - $offset, '8bit'));
            $html .= '<a class="mention" href="'.e(route('user.show', ['username' => $name])).'">'.e($whole).'</a>';
            $offset = $start + mb_strlen($whole, '8bit');
        }

        return new HtmlString($html.e(mb_substr($body, $offset, null, '8bit')));
    }
}
