<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\ViewContent;
use Illuminate\Support\HtmlString;

final class CodeTable
{
    private const KNOWN = [
        'co' => true, 're' => true, 'st' => true, 'es' => true, 'nu' => true, 'cn' => true, 'op' => true,
        'kw' => true, 'fn' => true, 'ty' => true, 'tg' => true, 'at' => true, 'va' => true, 'pp' => true,
        'hd' => true, 'em' => true, 'ad' => true, 'de' => true, 'ch' => true, 'pu' => true, 'er' => true,
    ];

    public static function render(ViewContent $content): HtmlString
    {
        $html = '<table class="paste-code" id="paste-code" dir="ltr" data-user-content><tbody>';
        foreach ($content->lines as $index => $segments) {
            $number = $index + 1;
            $html .= '<tr id="L'.$number.'"><td class="ln"><a href="#L'.$number.'">'.$number.'</a></td><td class="lc">';
            foreach ($segments as [$class, $text]) {
                $inner = self::text($text);
                $html .= isset(self::KNOWN[$class]) ? '<span class="t-'.$class.'">'.$inner.'</span>' : $inner;
            }
            $html .= "</td></tr>\n";
        }
        $html .= '</tbody></table>';

        return new HtmlString($html);
    }

    public static function inline(string $text): HtmlString
    {
        return new HtmlString(self::text($text));
    }

    public static function text(string $text): string
    {
        return DocumentView::marked($text, false);
    }

    public static function escape(string $value): string
    {
        return htmlspecialchars($value, ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML5, 'UTF-8');
    }
}
