<?php

declare(strict_types=1);

namespace App\View;

use App\Pay\Data\Chains;

final class Networks
{
    private const STANDARDS = [
        'ethereum' => 'ERC-20',
        'polygon' => 'ERC-20',
        'arbitrum' => 'ERC-20',
        'base' => 'ERC-20',
        'bsc' => 'BEP-20',
        'tron' => 'TRC-20',
        'solana' => 'SPL',
        'ton' => 'jetton',
    ];

    private const TXID_INPUTS = [
        'evm' => '0x[0-9a-fA-F]{64}',
        'hex' => '[0-9a-fA-F]{64}',
        'solana' => '[1-9A-HJ-NP-Za-km-z]{64,88}',
        'ton' => '[0-9a-fA-F]{64}|[A-Za-z0-9_\-]{43}=',
    ];

    public static function name(string $network): string
    {
        return Chains::NAMES[$network] ?? '-';
    }

    public static function asset(string $asset): string
    {
        return in_array($asset, Chains::ASSETS, true) ? $asset : '-';
    }

    public static function standard(string $network, string $asset): ?string
    {
        return in_array($asset, Chains::STABLECOINS, true) ? (self::STANDARDS[$network] ?? null) : null;
    }

    public static function label(string $network, string $asset): string
    {
        $standard = self::standard($network, $asset);

        return self::name($network).($standard !== null ? ' ('.$standard.')' : '');
    }

    public static function txidInput(string $network): ?string
    {
        return match (true) {
            in_array($network, Chains::EVM, true) => self::TXID_INPUTS['evm'],
            $network === 'tron', in_array($network, Chains::UTXO, true) => self::TXID_INPUTS['hex'],
            $network === 'solana', $network === 'ton' => self::TXID_INPUTS[$network],
            default => null,
        };
    }
}
