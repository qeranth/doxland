@use('App\View\Money')
@php
    $starsFor = static fn (int $cents): int => intdiv($cents * $set->starsPerUsd + 99, 100);
    $upgradeCents = $set->eliteUsdCents - $set->richUsdCents;
@endphp
<x-table :caption="__('admin.payments.prices.current')" class="kv">
<tbody>
<tr><th scope="row">{{ __('public.ranks.tiers.rich') }}<x-rank-badge rank="rich" /></th><td><bdi>{{ Money::usd($set->richUsdCents) }}</bdi> · <span class="meta"><bdi>{{ Money::stars($starsFor($set->richUsdCents)) }}</bdi></span></td></tr>
<tr><th scope="row">{{ __('public.ranks.tiers.elite') }}<x-rank-badge rank="elite" /></th><td><bdi>{{ Money::usd($set->eliteUsdCents) }}</bdi> · <span class="meta"><bdi>{{ Money::stars($starsFor($set->eliteUsdCents)) }}</bdi></span></td></tr>
<tr><th scope="row">{{ __('public.order.products.upgrade') }}</th><td><bdi>{{ Money::usd($upgradeCents) }}</bdi> · <span class="meta"><bdi>{{ Money::stars($starsFor($upgradeCents)) }}</bdi></span></td></tr>
<tr><th scope="row">{{ __('admin.payments.prices.stars_per_usd') }}</th><td>{{ $set->starsPerUsd }}</td></tr>
</tbody>
</x-table>
