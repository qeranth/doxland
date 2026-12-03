<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayCatalog
{
    /** @param list<PayProduct> $products */
    public function __construct(
        public int $priceVersion,
        public array $products,
        public PayMethods $methods,
        public ?PayCatalogAccount $account,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['price_version', 'products', 'methods', 'account']);
        $products = array_map(PayProduct::from(...), $r->objects('products', 3));
        $codes = array_map(static fn (PayProduct $product): string => $product->code, $products);
        sort($codes);
        $expected = PayProduct::CODES;
        sort($expected);
        if ($codes !== $expected) {
            $r->fail('products');
        }
        $account = $r->nullableObject('account');

        return new self(
            $r->int('price_version', 1),
            $products,
            PayMethods::from($r->object('methods')),
            $account === null ? null : PayCatalogAccount::from($account),
        );
    }

    public function product(string $code): ?PayProduct
    {
        foreach ($this->products as $product) {
            if ($product->code === $code) {
                return $product;
            }
        }

        return null;
    }

    /** @return list<PayNetwork> */
    public function offeredNetworks(): array
    {
        if (! $this->methods->crypto->enabled) {
            return [];
        }

        return array_values(array_filter(
            $this->methods->crypto->networks,
            static fn (PayNetwork $network): bool => $network->state !== 'down' && $network->state !== 'disabled' && $network->enabledAssets() !== [],
        ));
    }

    public function asset(string $network, string $asset): ?PayAsset
    {
        foreach ($this->offeredNetworks() as $candidate) {
            if ($candidate->code === $network) {
                foreach ($candidate->enabledAssets() as $item) {
                    if ($item->code === $asset) {
                        return $item;
                    }
                }
            }
        }

        return null;
    }
}
