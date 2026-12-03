<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

enum Kind: string
{
    case Text = 'text';
    case Code = 'code';
    case Mixed = 'mixed';
    case Data = 'data';
    case Log = 'log';
    case Diff = 'diff';
    case Markdown = 'markdown';
    case Art = 'art';

    public const PATTERN = 'text|code|mixed|data|log|diff|markdown|art';

    public static function parse(mixed $value): ?self
    {
        return is_string($value) ? self::tryFrom($value) : null;
    }
}
