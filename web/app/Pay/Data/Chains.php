<?php

declare(strict_types=1);

namespace App\Pay\Data;

final class Chains
{
    public const NETWORKS = ['bitcoin', 'litecoin', 'ethereum', 'bsc', 'polygon', 'arbitrum', 'base', 'tron', 'solana', 'ton'];

    public const ASSETS = ['BTC', 'LTC', 'ETH', 'BNB', 'POL', 'TRX', 'SOL', 'TON', 'USDT', 'USDC'];

    public const NAMES = [
        'bitcoin' => 'Bitcoin',
        'litecoin' => 'Litecoin',
        'ethereum' => 'Ethereum',
        'bsc' => 'BNB Smart Chain',
        'polygon' => 'Polygon',
        'arbitrum' => 'Arbitrum One',
        'base' => 'Base',
        'tron' => 'TRON',
        'solana' => 'Solana',
        'ton' => 'TON',
    ];

    public const EVM = ['ethereum', 'bsc', 'polygon', 'arbitrum', 'base'];

    public const UTXO = ['bitcoin', 'litecoin'];

    public const STABLECOINS = ['USDT', 'USDC'];

    public const DECIMALS = [
        'bitcoin.BTC' => 8,
        'litecoin.LTC' => 8,
        'ethereum.ETH' => 18,
        'ethereum.USDT' => 6,
        'ethereum.USDC' => 6,
        'bsc.BNB' => 18,
        'bsc.USDT' => 18,
        'bsc.USDC' => 18,
        'polygon.POL' => 18,
        'polygon.USDT' => 6,
        'polygon.USDC' => 6,
        'arbitrum.ETH' => 18,
        'arbitrum.USDT' => 6,
        'arbitrum.USDC' => 6,
        'base.ETH' => 18,
        'base.USDC' => 6,
        'base.USDT' => 6,
        'tron.TRX' => 6,
        'tron.USDT' => 6,
        'solana.SOL' => 9,
        'solana.USDT' => 6,
        'solana.USDC' => 6,
        'ton.TON' => 9,
        'ton.USDT' => 6,
    ];

    public const POSITIVE_AMOUNT = '/\A[1-9][0-9]{0,77}\z/';

    public const AMOUNT_TEXT = '/\A(0|[1-9][0-9]{0,77})(\.[0-9]{0,77}[1-9])?\z/';

    public const TG_LINK = '#\Ahttps://t\.me/[A-Za-z0-9_$/?=.-]{1,200}\z#';

    public const REF = '/\A[0-9a-hjkmnp-tv-z]{16}\z/';

    public const FINGERPRINT = '/\A[0-9A-HJKMNP-TV-Z]{4}(-[0-9A-HJKMNP-TV-Z]{4}){3}\z/';

    public const TON_COMMENT = '/\Adx[0-9a-hjkmnp-tv-z]{16}\z/';

    public const BASE58 = '/\A[1-9A-HJ-NP-Za-km-z]{32,44}\z/';

    public const URI_MAX = 512;

    private const ADDRESSES = [
        'evm' => '/\A0x[0-9a-fA-F]{40}\z/',
        'tron' => '/\AT[1-9A-HJ-NP-Za-km-z]{33}\z/',
        'solana' => self::BASE58,
        'ton' => '/\A(?:UQ[A-Za-z0-9_-]{46}|0:[0-9a-f]{64})\z/',
        'bitcoin' => '/\Abc1q[02-9ac-hj-np-z]{38}\z/',
        'litecoin' => '/\Altc1q[02-9ac-hj-np-z]{38}\z/',
    ];

    private const TXIDS = [
        'evm' => '/\A0x[0-9a-f]{64}\z/',
        'hex' => '/\A[0-9a-f]{64}\z/',
        'solana' => '/\A[1-9A-HJ-NP-Za-km-z]{64,88}\z/',
        'ton' => '/\A(?:[0-9a-f]{64}|[A-Za-z0-9_-]{43}=)\z/',
    ];

    private const URI_PREFIXES = [
        'bitcoin' => 'bitcoin:',
        'litecoin' => 'litecoin:',
        'solana' => 'solana:',
        'ton' => 'ton://transfer/',
    ];

    private const BASE58_ALPHABET = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';

    public static function pair(string $network, string $asset): bool
    {
        return self::decimals($network, $asset) !== null;
    }

    public static function decimals(string $network, string $asset): ?int
    {
        $key = $network.'.'.$asset;

        return array_key_exists($key, self::DECIMALS) ? self::DECIMALS[$key] : null;
    }

    public static function addressPattern(string $network): string
    {
        return self::ADDRESSES[in_array($network, self::EVM, true) ? 'evm' : $network] ?? '/\A(?!)\z/';
    }

    public static function txidPattern(string $network): string
    {
        return match (true) {
            in_array($network, self::EVM, true) => self::TXIDS['evm'],
            $network === 'tron', in_array($network, self::UTXO, true) => self::TXIDS['hex'],
            $network === 'solana' => self::TXIDS['solana'],
            $network === 'ton' => self::TXIDS['ton'],
            default => '/\A(?!)\z/',
        };
    }

    public static function uriPrefix(string $network): ?string
    {
        if ($network === 'tron') {
            return null;
        }

        return in_array($network, self::EVM, true) ? 'ethereum:' : (self::URI_PREFIXES[$network] ?? null);
    }

    public static function decimalText(string $amount, int $decimals): string
    {
        if ($decimals === 0) {
            return $amount;
        }
        $padded = mb_str_pad($amount, $decimals + 1, '0', STR_PAD_LEFT);
        $whole = mb_substr($padded, 0, mb_strlen($padded) - $decimals);
        $fraction = rtrim(mb_substr($padded, -$decimals), '0');

        return $fraction === '' ? $whole : $whole.'.'.$fraction;
    }

    public static function atomic(string $decimal, int $decimals): ?string
    {
        $decimal = trim($decimal);
        if (preg_match('/\A(0|[1-9][0-9]{0,59})(?:\.([0-9]{1,'.max(1, $decimals).'}))?\z/', $decimal, $match) !== 1 || ($decimals === 0 && isset($match[2]))) {
            return null;
        }
        $atomic = ltrim($match[1].mb_str_pad($match[2] ?? '', $decimals, '0'), '0');

        return $atomic === '' || mb_strlen($atomic) > 78 ? null : $atomic;
    }

    public static function normaliseTxid(string $network, string $txid): ?string
    {
        $txid = trim($txid);
        if (in_array($network, self::EVM, true) || $network === 'tron' || in_array($network, self::UTXO, true)) {
            $txid = mb_strtolower($txid);
        }
        if ($network === 'ton' && preg_match('/\A[0-9A-Fa-f]{64}\z/', $txid) === 1) {
            $txid = mb_strtolower($txid);
        }
        if ($network === 'ton') {
            $txid = strtr($txid, '+/', '-_');
        }
        if (mb_strlen($txid, '8bit') > 128 || preg_match(self::txidPattern($network), $txid) !== 1) {
            return null;
        }
        if ($network === 'solana' && self::base58Length($txid) !== 64) {
            return null;
        }

        return $txid;
    }

    public static function base58Length(string $text): ?int
    {
        $bytes = [];
        $length = mb_strlen($text, '8bit');
        for ($i = 0; $i < $length; $i++) {
            $carry = mb_strpos(self::BASE58_ALPHABET, $text[$i], 0, '8bit');
            if ($carry === false) {
                return null;
            }
            foreach ($bytes as $index => $byte) {
                $carry += $byte * 58;
                $bytes[$index] = $carry & 0xFF;
                $carry >>= 8;
            }
            while ($carry > 0) {
                $bytes[] = $carry & 0xFF;
                $carry >>= 8;
            }
        }
        $zeros = strspn($text, '1');

        return $zeros + count($bytes);
    }
}
