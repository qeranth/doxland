<?php

declare(strict_types=1);

namespace App\Support;

use App\Auth\Base32;
use App\Core\MisconfiguredService;
use Illuminate\Http\Request;

final class Onion
{
    public const ATTRIBUTE = 'doxland.origin';

    public const ORIGIN = 'onion';

    public const SESSION_COOKIE = 'doxland_session';

    private const HOST = '/\A[a-z2-7]{55}d\.onion\z/';

    private const CIRCUIT_PREFIX = "\xfc\x00\xde\xad\xbe\xef\x4d\xad\x00\x00\x00\x00";

    private const VERSION = "\x03";

    public static function host(): ?string
    {
        $host = config('doxland.onion.host');
        if ($host === null || $host === '') {
            return null;
        }
        if (! is_string($host) || ! self::valid($host) || $host === SiteUrl::clear()['host']) {
            throw new MisconfiguredService('DOXLAND_ONION_HOST');
        }

        return $host;
    }

    public static function clearHost(): string
    {
        return SiteUrl::clear()['authority'];
    }

    /** @return list<string> */
    public static function trustedHosts(): array
    {
        $hosts = ['^'.preg_quote(SiteUrl::clear()['host']).'$'];
        $onion = self::host();
        if ($onion !== null) {
            $hosts[] = '^'.preg_quote($onion).'$';
        }

        return $hosts;
    }

    public static function via(Request $request): bool
    {
        return $request->attributes->get(self::ATTRIBUTE) === self::ORIGIN;
    }

    public static function valid(string $host): bool
    {
        if (preg_match(self::HOST, $host) !== 1) {
            return false;
        }
        $raw = Base32::decode(mb_strtoupper(mb_substr($host, 0, 56)));
        if ($raw === null || mb_strlen($raw, '8bit') !== 35 || $raw[34] !== self::VERSION) {
            return false;
        }
        $sum = hash('sha3-256', '.onion checksum'.mb_substr($raw, 0, 32, '8bit').self::VERSION, true);

        return hash_equals(mb_substr($sum, 0, 2, '8bit'), mb_substr($raw, 32, 2, '8bit'));
    }

    public static function isCircuit(string $ip): bool
    {
        if (filter_var($ip, FILTER_VALIDATE_IP, FILTER_FLAG_IPV6) === false) {
            return false;
        }
        $packed = inet_pton($ip);

        return is_string($packed) && mb_strlen($packed, '8bit') === 16 && str_starts_with($packed, self::CIRCUIT_PREFIX);
    }
}
