<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayNetwork
{
    public const STATES = ['ok', 'degraded', 'lagging', 'down', 'disabled'];

    /**
     * @param  'ok'|'degraded'|'lagging'|'down'|'disabled'  $state
     * @param  list<PayAsset>  $assets
     */
    public function __construct(
        public string $code,
        public string $state,
        public array $assets,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['code', 'state', 'assets']);
        $code = $r->enum('code', Chains::NETWORKS);
        $assets = [];
        foreach ($r->objects('assets', 3) as $item) {
            $asset = PayAsset::from($item, $code);
            foreach ($assets as $seen) {
                if ($seen->code === $asset->code) {
                    $r->fail('assets');
                }
            }
            $assets[] = $asset;
        }

        return new self($code, $r->enum('state', self::STATES), $assets);
    }

    /** @return list<PayAsset> */
    public function enabledAssets(): array
    {
        return array_values(array_filter($this->assets, static fn (PayAsset $asset): bool => $asset->enabled));
    }
}
