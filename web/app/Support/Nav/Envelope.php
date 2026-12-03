<?php

declare(strict_types=1);

namespace App\Support\Nav;

use InvalidArgumentException;
use JsonException;

final class Envelope
{
    public const MEMBERS = ['v', 'status', 'url', 'title', 'lang', 'dir', 'head', 'shell', 'page', 'main'];

    public const HEAD = ['robots', 'canonical', 'og'];

    public const OG = ['title', 'description', 'image'];

    public const SHELL = ['head', 'section', 'account', 'session', 'role', 'rank', 'unread', 'crew', 'theme', 'assets'];

    public const PAGE = ['modules', 'class', 'tabs', 'focus'];

    public const MAX_MAIN_BYTES = 2_097_152;

    public const MAX_BYTES = 2_228_224;

    public const MAX_URL = 2048;

    public const MAX_TITLE = 300;

    public const MAX_MODULES = 3;

    public const MAX_UNREAD = 99_999;

    public const ROBOTS = ['noindex', 'noindex, nofollow'];

    public const ROLES = ['guest', 'user', 'moderator', 'admin'];

    public const RANKS = ['rich', 'elite'];

    public const PATH = '#\A/(?!/)[^?\#\s\\\\]{0,2047}\z#u';

    public const LANG = '/\A[a-z]{2,3}(?:-[A-Z]{2})?\z/';

    public const SESSION = '/\A(?:guest|[A-Za-z0-9_-]{22})\z/';

    public const THEME = '/\A[a-z][a-z0-9-]{1,23}\z/';

    public const MODULE = '/\A[a-z][a-z0-9-]{1,31}\z/';

    public const TABS = '/\A[a-z_]{1,24}\z/';

    public const FOCUS = '/\A[A-Za-z][A-Za-z0-9_-]{0,63}\z/';

    public const CREW = '/\A[a-z][a-z0-9]{1,4}\z/';

    public const ASSETS = '/\A[0-9a-f]{64}\z/';

    public const FLAGS = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR;

    /** @param array<string, mixed> $envelope */
    public static function encode(array $envelope): string
    {
        $checked = self::check($envelope);
        if ($checked === null) {
            throw new InvalidArgumentException('The envelope breaks the version 1 format.');
        }

        return json_encode($checked, self::FLAGS);
    }

    /** @return array<string, mixed>|null */
    public static function parse(string $body): ?array
    {
        if ($body === '' || $body[0] !== '{' || mb_strlen($body, '8bit') > self::MAX_BYTES) {
            return null;
        }
        try {
            $decoded = json_decode($body, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }

        return is_array($decoded) ? self::check($decoded) : null;
    }

    /**
     * @param  array<array-key, mixed>  $value
     * @return array<string, mixed>|null
     */
    public static function check(array $value): ?array
    {
        if (array_keys($value) !== self::MEMBERS || $value['v'] !== Nav::VERSION
            || ! in_array($value['status'], Nav::STATUSES, true)
            || ! self::path($value['url']) || ! self::text($value['title'], self::MAX_TITLE)
            || ! is_string($value['lang']) || preg_match(self::LANG, $value['lang']) !== 1
            || ($value['dir'] !== 'ltr' && $value['dir'] !== 'rtl')
            || ! is_array($value['head']) || ! self::head($value['head'])
            || ! is_array($value['shell']) || ! self::shell($value['shell'])
            || ! is_array($value['page']) || ! self::page($value['page'])
            || ! is_string($value['main']) || mb_strlen($value['main'], '8bit') > self::MAX_MAIN_BYTES || ! mb_check_encoding($value['main'], 'UTF-8')) {
            return null;
        }
        $out = [];
        foreach (self::MEMBERS as $member) {
            $out[$member] = $value[$member];
        }

        return $out;
    }

    /**
     * @param  array<string, mixed>  $envelope
     * @param  array<string, mixed>  $changes
     */
    public static function with(array $envelope, array $changes): string
    {
        foreach ($changes as $member => $change) {
            if ($member === 'class') {
                $page = is_array($envelope['page'] ?? null) ? $envelope['page'] : [];
                $page['class'] = $change;
                $envelope['page'] = $page;

                continue;
            }
            $envelope[$member] = $change;
        }

        return self::encode($envelope);
    }

    public static function main(string $body): ?string
    {
        $envelope = self::parse($body);

        return is_string($envelope['main'] ?? null) ? $envelope['main'] : null;
    }

    /** @param callable(string): string $map */
    public static function mapMain(string $body, callable $map): ?string
    {
        $envelope = self::parse($body);
        if ($envelope === null || ! is_string($envelope['main'])) {
            return null;
        }
        $envelope['main'] = $map($envelope['main']);

        return self::check($envelope) === null ? null : json_encode($envelope, self::FLAGS);
    }

    private static function path(mixed $value): bool
    {
        return is_string($value) && mb_strlen($value, '8bit') <= self::MAX_URL && preg_match(self::PATH, $value) === 1;
    }

    private static function text(mixed $value, int $max): bool
    {
        return is_string($value) && $value !== '' && mb_check_encoding($value, 'UTF-8') && mb_strlen($value) <= $max;
    }

    private static function url(mixed $value): bool
    {
        return is_string($value) && mb_strlen($value, '8bit') <= self::MAX_URL && preg_match('#\Ahttps?://[^\s"<>]+\z#', $value) === 1;
    }

    /** @param array<array-key, mixed> $head */
    private static function head(array $head): bool
    {
        if (array_keys($head) !== self::HEAD || ($head['robots'] !== null && ! in_array($head['robots'], self::ROBOTS, true))
            || ($head['canonical'] !== null && ! self::url($head['canonical']))) {
            return false;
        }
        $og = $head['og'];
        if ($og === null) {
            return true;
        }

        return is_array($og) && array_keys($og) === self::OG && self::text($og['title'], self::MAX_TITLE)
            && ($og['description'] === null || (is_string($og['description']) && mb_check_encoding($og['description'], 'UTF-8') && mb_strlen($og['description']) <= self::MAX_TITLE))
            && self::url($og['image']);
    }

    /** @param array<array-key, mixed> $shell */
    private static function shell(array $shell): bool
    {
        return array_keys($shell) === self::SHELL
            && in_array($shell['head'], ['full', 'compact'], true)
            && ($shell['section'] === null || in_array($shell['section'], ['new', 'browse', 'search'], true))
            && ($shell['account'] === null || in_array($shell['account'], ['login', 'inbox', 'me'], true))
            && is_string($shell['session']) && preg_match(self::SESSION, $shell['session']) === 1
            && in_array($shell['role'], self::ROLES, true)
            && ($shell['rank'] === null || in_array($shell['rank'], self::RANKS, true))
            && is_int($shell['unread']) && $shell['unread'] >= 0 && $shell['unread'] <= self::MAX_UNREAD
            && ($shell['crew'] === null || (is_string($shell['crew']) && preg_match(self::CREW, $shell['crew']) === 1))
            && is_string($shell['theme']) && preg_match(self::THEME, $shell['theme']) === 1
            && is_string($shell['assets']) && preg_match(self::ASSETS, $shell['assets']) === 1;
    }

    /** @param array<array-key, mixed> $page */
    private static function page(array $page): bool
    {
        if (array_keys($page) !== self::PAGE || ! is_array($page['modules']) || ! array_is_list($page['modules'])
            || count($page['modules']) > self::MAX_MODULES || ! in_array($page['class'], Nav::CLASSES, true)
            || ($page['tabs'] !== null && (! is_string($page['tabs']) || preg_match(self::TABS, $page['tabs']) !== 1))
            || ($page['focus'] !== null && (! is_string($page['focus']) || preg_match(self::FOCUS, $page['focus']) !== 1))) {
            return false;
        }
        foreach ($page['modules'] as $module) {
            if (! is_string($module) || preg_match(self::MODULE, $module) !== 1) {
                return false;
            }
        }

        return count(array_unique($page['modules'])) === count($page['modules']);
    }
}
