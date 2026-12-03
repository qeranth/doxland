<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayPricePreview
{
    public const WARNINGS = ['price_lowered', 'stars_margin_thin'];

    public const THIN_MARGIN_BPS = 2000;

    /**
     * @param  list<PayPriceChange>  $products
     * @param  list<value-of<self::WARNINGS>>  $warnings
     */
    public function __construct(
        public int $currentVersion,
        public int $oldStarsPerUsd,
        public int $newStarsPerUsd,
        public array $products,
        public int $openOrders,
        public int $marginBps,
        public array $warnings,
        public string $reason,
    ) {}

    public static function from(Reader $r, PayPriceSet $current, int $newStarsPerUsd, string $reason): self
    {
        $r->require(['current_version', 'products', 'open_orders', 'stars_margin_bps']);
        $products = array_map(PayPriceChange::from(...), $r->objects('products', 3));
        $codes = array_map(static fn (PayPriceChange $change): string => $change->code, $products);
        sort($codes);
        $expected = PayProduct::CODES;
        sort($expected);
        $version = $r->int('current_version', 1);
        if ($codes !== $expected || $version !== $current->version) {
            $r->fail('products');
        }
        $margin = $r->int('stars_margin_bps', -1_000_000, 1_000_000);
        $warnings = [];
        foreach ($products as $product) {
            if ($product->newCents < $product->oldCents) {
                $warnings[] = 'price_lowered';
                break;
            }
        }
        if ($margin < self::THIN_MARGIN_BPS) {
            $warnings[] = 'stars_margin_thin';
        }

        return new self($version, $current->starsPerUsd, $newStarsPerUsd, $products, $r->int('open_orders', 0, 1_000_000), $margin, $warnings, $reason);
    }
}
