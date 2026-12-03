<?php

declare(strict_types=1);

namespace App\Support;

use Normalizer;

final class CrewText
{
    public const TAG = '/\A[a-z][a-z0-9]{1,4}\z/';

    public const NAME_MIN = 3;

    public const NAME_MAX = 40;

    public const DESCRIPTION_MAX = 500;

    private const NAME = '/\A[\p{L}\p{M}\p{Nd}]+(?:[ .\'_-][\p{L}\p{M}\p{Nd}]+|[.\'_-])*\z/u';

    public static function tag(mixed $input): ?string
    {
        if (! is_string($input) || mb_strlen($input, '8bit') > 16) {
            return null;
        }
        $tag = mb_strtolower(trim($input));

        return preg_match(self::TAG, $tag) === 1 ? $tag : null;
    }

    public static function name(mixed $input): ?string
    {
        if (! is_string($input) || mb_strlen($input, '8bit') > 400 || ! mb_check_encoding($input, 'UTF-8')) {
            return null;
        }
        $normal = Normalizer::normalize(trim($input), Normalizer::FORM_C);
        if (! is_string($normal)) {
            return null;
        }
        $length = mb_strlen($normal);
        if ($length < self::NAME_MIN || $length > self::NAME_MAX || str_contains($normal, '  ') || str_contains($normal, '@')
            || preg_match('~(?:https?:|www\.|://)~i', $normal) === 1 || preg_match(self::NAME, $normal) !== 1) {
            return null;
        }

        return $normal;
    }

    public static function description(mixed $input): ?string
    {
        $field = TextField::block($input, 0, self::DESCRIPTION_MAX);

        return $field->ok() ? $field->value : null;
    }
}
