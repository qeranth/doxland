<?php

declare(strict_types=1);

namespace App\Support;

use App\Core\MisconfiguredService;
use InvalidArgumentException;

final class SiteUrl
{
    private const ORIGIN = '#\A(https?)://([A-Za-z0-9.-]{1,253}|\[[0-9A-Fa-f:.]{2,45}\])(?::([0-9]{1,5}))?/?\z#';

    private const PATH = '#\A/[A-Za-z0-9._~%/-]*\z#';

    public static function base(): string
    {
        return self::parts(config('app.url'))['origin'];
    }

    public static function host(): string
    {
        return self::parts(config('app.url'))['host'];
    }

    public static function to(string $path): string
    {
        if (preg_match(self::PATH, $path) !== 1 || str_contains($path, '//')) {
            throw new InvalidArgumentException('Invalid site path.');
        }

        return self::base().$path;
    }

    public static function paste(string $id): string
    {
        return self::to('/p/'.$id);
    }

    public static function hostIsIpLiteral(): bool
    {
        $host = self::host();

        return str_starts_with($host, '[') || filter_var($host, FILTER_VALIDATE_IP) !== false;
    }

    /** @return array{origin: string, host: string, authority: string} */
    public static function clear(): array
    {
        return self::parts(config('doxland.onion.clear'));
    }

    /** @return array{origin: string, host: string, authority: string} */
    private static function parts(mixed $configured): array
    {
        if (! is_string($configured) || preg_match(self::ORIGIN, $configured, $match) !== 1) {
            throw new MisconfiguredService('APP_URL');
        }
        $host = mb_strtolower($match[2]);
        $port = $match[3] ?? '';
        if ($port !== '' && ((int) $port < 1 || (int) $port > 65535 || str_starts_with($port, '0'))) {
            throw new MisconfiguredService('APP_URL');
        }
        $default = ($match[1] === 'https' && $port === '443') || ($match[1] === 'http' && $port === '80');
        $authority = $host.($port === '' || $default ? '' : ':'.$port);

        return [
            'origin' => $match[1].'://'.$authority,
            'host' => $host,
            'authority' => $authority,
        ];
    }
}
