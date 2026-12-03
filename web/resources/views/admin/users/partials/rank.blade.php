@use('App\View\Money')
@use('App\View\When')
<h4>{{ __('admin.users.rank.title') }}</h4>
@if ($payAccount === null)
<p class="tag-danger">{{ __('admin.users.rank.unavailable') }}</p>
@else
<x-table :caption="__('admin.users.rank.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.users.rank.rank') }}</th><td>@if ($payAccount->displayRank() === null)<span class="meta">{{ __('account.rank.none') }}</span>@else{{ __('public.ranks.tiers.'.$payAccount->rank) }}<x-rank-badge :rank="$payAccount->displayRank()" />@endif <span class="meta">· {{ __('admin.users.rank.version', ['version' => App\View\Format::number($payAccount->version)]) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.users.rank.credit') }}</th><td><bdi>{{ Money::usd($payAccount->creditCents) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.users.rank.open_orders') }}</th><td>{{ App\View\Format::number($payAccount->openOrders) }}</td></tr>
<tr><th scope="row">{{ __('admin.users.rank.payments') }}</th><td>@if ($payAccount->frozen)<span class="tag-danger">{{ __('admin.users.frozen') }}</span> {{ __('admin.users.rank.frozen_hint') }}@else{{ __('admin.users.rank.open') }}@endif</td></tr>
</tbody>
</x-table>
@if ($payAccount->grants !== [])
<ol class="acct-rows" aria-label="{{ __('admin.users.rank.grants') }}">
@foreach ($payAccount->grants as $grant)
<li class="acct-line"><span>{{ __('public.ranks.tiers.'.$grant->rank) }}<x-rank-badge :rank="$grant->rank" /> · {{ __('account.rank.grant_kinds.'.$grant->kind) }} · {{ When::html($grant->grantedAt) }}@if ($grant->orderRef !== null) · <a href="{{ url('/admin/payments/orders/'.rawurlencode($grant->orderRef)) }}"><code dir="ltr">{{ Money::ref($grant->orderRef) }}</code></a>@endif · @if ($grant->revokedAt === null){{ __('account.rank.active') }}@else<span class="tag-danger">{{ __('account.rank.revoked') }}</span> {{ When::html($grant->revokedAt) }} <span class="meta">{{ __('account.rank.revoke_kinds.'.($grant->revokeKind ?? 'admin')) }}</span>@endif</span></li>
@endforeach
</ol>
@endif
@endif
