<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayHealth
{
    /**
     * @param  list<PayWatcher>  $watchers
     * @param  list<PayOracleAsset>  $oracle
     * @param  list<PayAdminNetwork>  $networks
     * @param  array<'core'|'tgbot', array{pending: int, dead: int}>  $outbox
     */
    public function __construct(
        public array $watchers,
        public array $oracle,
        public array $networks,
        public array $outbox,
        public PayInvariants $invariants,
    ) {}

    public static function from(Reader $r, PayInvariants $invariants): self
    {
        $r->require(['watchers', 'oracle', 'networks', 'outbox']);
        $outbox = [];
        foreach ($r->map('outbox', '/\A(core|tgbot)\z/', 2) as $target => $counts) {
            $counts->require(['pending', 'dead']);
            $outbox[$target === 'core' ? 'core' : 'tgbot'] = ['pending' => $counts->int('pending', 0), 'dead' => $counts->int('dead', 0)];
        }

        return new self(
            array_map(PayWatcher::from(...), $r->objects('watchers', count(Chains::NETWORKS))),
            array_map(PayOracleAsset::from(...), $r->objects('oracle', count(Chains::ASSETS))),
            array_map(PayAdminNetwork::from(...), $r->objects('networks', count(Chains::NETWORKS))),
            $outbox,
            $invariants,
        );
    }
}
