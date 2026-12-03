@use('App\View\Format')
@use('App\View\Money')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('account.rank.title'))

@php
    $shown = $account->displayRank();
    $active = array_values(array_filter($account->grants, static fn ($grant): bool => $grant->revokedAt === null));
    $since = $active !== [] ? min(array_map(static fn ($grant) => $grant->grantedAt, $active)) : null;
    $latest = $orders[0] ?? null;
@endphp

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'rank'])
<h3>{{ __('account.rank.title') }}</h3>
@if ($account->frozen)
<x-notice type="info">{{ __('account.rank.frozen') }}</x-notice>
@endif
<ul class="acct-rows">
<li class="acct-line"><span>{{ __('account.rank.current') }}: @if ($shown === null){{ __('account.rank.none') }}@else{{ __('public.ranks.tiers.'.$shown) }}<x-rank-badge :rank="$shown" />@if ($since !== null) <span class="meta">· {{ __('account.rank.since', ['date' => When::date($since)]) }}</span>@endif @endif</span></li>
<li class="acct-line"><span>{{ __('account.rank.credit') }}: <bdi>{{ Money::usd($account->creditCents) }}</bdi></span> <span class="meta">{{ __('account.rank.credit_hint') }}</span></li>
@if ($account->openOrders > 0)
<li class="acct-line"><span>{{ __('account.rank.open_orders') }}: {{ Format::number($account->openOrders) }}</span></li>
@endif
</ul>
@if ($latest !== null)
<h3>{{ __('account.rank.latest_order') }}</h3>
@include('account.partials.rank-orders', ['items' => [$latest]])
@endif
<p class="actions">@if ($account->rank === 'rich' && ! $account->frozen)<a class="btn primary" href="{{ route('ranks.buy', ['product' => 'upgrade']) }}">[&nbsp;{{ __('account.rank.upgrade') }}&nbsp;]</a> @endif<a href="{{ route('ranks') }}">[&nbsp;{{ __('account.rank.see_ranks') }}&nbsp;]</a></p>
<p class="hint">{{ __('account.rank.boundary') }}</p>

@if (count($orders) > 1)
<h3>{{ __('account.rank.orders') }}</h3>
@include('account.partials.rank-orders', ['items' => array_slice($orders, 1)])
<p class="more"><a href="{{ route('account.rank.orders') }}">[&nbsp;{{ __('account.rank.all_orders') }}&nbsp;]</a></p>
@endif

@if ($credit !== [])
<h3>{{ __('account.rank.credit_history') }}</h3>
@include('account.partials.rank-credit', ['items' => $credit])
<p class="more"><a href="{{ route('account.rank.credit') }}">[&nbsp;{{ __('account.rank.all_credit') }}&nbsp;]</a></p>
@endif

<details class="more">
<summary>[&nbsp;{{ __('account.rank.grants') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
@if ($account->grants !== [])
<ol class="acct-rows" aria-label="{{ __('account.rank.grants') }}">
@foreach ($account->grants as $grant)
<li class="acct-line"><span>{{ __('public.ranks.tiers.'.$grant->rank) }}<x-rank-badge :rank="$grant->rank" /> · {{ __('account.rank.grant_kinds.'.$grant->kind) }} · {{ When::html($grant->grantedAt) }}@if ($grant->orderRef !== null) · <a href="{{ route('ranks.order', ['ref' => $grant->orderRef]) }}"><code dir="ltr">{{ Money::ref($grant->orderRef) }}</code></a>@endif · @if ($grant->revokedAt === null){{ __('account.rank.active') }}@else<span class="tag-danger">{{ __('account.rank.revoked') }}</span> {{ When::html($grant->revokedAt) }} <span class="meta">{{ __('account.rank.revoke_kinds.'.($grant->revokeKind ?? 'admin')) }}</span>@endif</span></li>
@endforeach
</ol>
@else
<p class="meta">{{ __('account.rank.no_grants') }}</p>
@endif
</div>
</details>
</div>
@endsection
