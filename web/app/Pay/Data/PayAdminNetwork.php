<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayAdminNetwork
{
    /**
     * @param  list<PayNetworkAsset>  $assets
     * @param  list<PayRetiredAddress>  $retired
     */
    public function __construct(
        public string $code,
        public bool $enabled,
        public array $assets,
        public ?PayNetworkAddress $address,
        public ?PayNetworkXpub $xpub,
        public array $retired,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['code', 'enabled', 'assets', 'address', 'xpub', 'retired']);
        $code = $r->enum('code', Chains::NETWORKS);
        $assets = array_map(static fn (Reader $item): PayNetworkAsset => PayNetworkAsset::from($item, $code), $r->objects('assets', 3));
        $utxo = in_array($code, Chains::UTXO, true);
        $address = $r->nullableObject('address');
        $xpub = $r->nullableObject('xpub');
        if (($utxo && $address !== null) || (! $utxo && $xpub !== null)) {
            $r->fail('address');
        }

        return new self(
            $code,
            $r->bool('enabled'),
            $assets,
            $address === null ? null : PayNetworkAddress::from($address, $code),
            $xpub === null ? null : PayNetworkXpub::from($xpub),
            array_map(static fn (Reader $item): PayRetiredAddress => PayRetiredAddress::from($item, $code), $r->objects('retired', 100)),
        );
    }
}
