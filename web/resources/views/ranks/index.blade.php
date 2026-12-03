@use('App\View\Composers\SiteComposer')
@use('App\View\Format')
@use('App\View\Money')
@use('App\Core\Data\Rank')
@extends('layouts.site')

@section('title', __('public.ranks.title'))

@php
    $tierNames = ['guest', 'user', 'rich', 'elite'];
    $byTier = [];
    foreach ($tiers as $tier) {
        $byTier[$tier->tier] = $tier;
    }
    $expiryOrder = ['10m', '1h', '1d', '1w', '1M', '1y', 'never'];
    $dash = '-';
    $perHour = static fn (array $quota): int => $quota['w'] > 0 ? intdiv($quota['q'] * 3600, $quota['w']) : 0;
    $rows = [];
    foreach ($tierNames as $name) {
        $tier = $byTier[$name] ?? null;
        if ($tier === null) {
            continue;
        }
        $longest = null;
        foreach ($expiryOrder as $expiry) {
            if (in_array($expiry, $tier->expiries, true)) {
                $longest = $expiry;
            }
        }
        $paid = in_array($name, Rank::PAID, true);
        $apiCreate = is_array($tier->api) ? ($tier->api['paste_create'] ?? null) : null;
        $rows['size'][$name] = Format::bytes($tier->contentBytes);
        $rows['expiry'][$name] = $longest !== null ? __('public.expiry.'.$longest) : $dash;
        $rows['hourly'][$name] = Format::number($perHour($tier->pasteCreate));
        $rows['pow'][$name] = $tier->pow ? __('public.ranks.yes') : __('public.ranks.no');
        $rows['revisions'][$name] = $tier->revisions > 0 ? Format::number($tier->revisions) : $dash;
        $rows['collections'][$name] = $tier->collections > 0 ? Format::fraction($tier->collections, $tier->collectionItems) : $dash;
        $rows['api'][$name] = $apiCreate !== null ? Format::number($perHour($apiCreate)) : $dash;
        $rows['themes'][$name] = $paid ? __('public.ranks.values.themes_all') : __('public.ranks.values.themes_free');
        $rows['reactions'][$name] = $paid ? __('public.ranks.values.reactions') : $dash;
        $rows['banner'][$name] = $paid ? __('public.ranks.yes') : $dash;
        $rows['bio'][$name] = $tier->bioChars > 0 && $tier->pins > 0 ? __('public.ranks.showcase_value', ['pins' => Format::number($tier->pins)]) : $dash;
    }
    $columns = array_values(array_filter($tierNames, static fn (string $name): bool => isset($byTier[$name])));
    $paying = $catalog->offeredNetworks() !== [] || $catalog->methods->stars->enabled || $catalog->methods->credit->enabled;
    $frozen = $catalog->account !== null && $catalog->account->frozen;
    $buyable = static fn (?object $item): bool => $signedIn && $paying && ! $frozen && $item !== null && $item->offered;
    $upgrade = $catalog->product('upgrade');
    $channel = str_starts_with($channelUrl, 'https://t.me/') ? SiteComposer::channel(mb_substr($channelUrl, 13)) : null;
    $tierLabel = static fn (string $name): string => __('public.ranks.tiers.'.$name);
@endphp

@section('content')
<h2>{{ __('public.ranks.title') }}</h2>
<p class="lead">{{ __('public.ranks.intro') }}</p>
@if (! $paying)
<x-notice type="info">{{ __('public.ranks.closed') }}</x-notice>
@elseif ($frozen)
<x-notice type="error">{{ __('public.ranks.frozen') }}</x-notice>
@endif
@if ($signedIn)
<p class="meta">@if ($rank === null){{ __('public.ranks.you_are_user') }}@else{{ __('public.ranks.you_are') }}<x-rank-badge :rank="$rank" />@endif <a class="nowrap" href="{{ route('account.rank') }}">[&nbsp;{{ __('public.ranks.my_rank') }}&nbsp;]</a></p>
@if ($upgrade !== null && $buyable($upgrade))
<p><a class="btn" href="{{ route('ranks.buy', ['product' => 'upgrade']) }}">[&nbsp;{{ __('public.ranks.upgrade', ['price' => Money::usd($upgrade->usdCents)]) }}&nbsp;]</a> <span class="meta"><bdi>{{ Money::stars($upgrade->stars) }}</bdi></span></p>
@endif
@endif
<div class="ranks-narrow tiers">
@foreach ($columns as $name)
@php($item = $catalog->product($name))
<section @class(['tier-card', 'yours' => $signedIn && (($rank ?? 'user') === $name)]) aria-labelledby="tier-{{ $name }}">
<h3 id="tier-{{ $name }}">@if (in_array($name, Rank::PAID, true))<x-rank-badge :rank="$name" />@else{{ $tierLabel($name) }}@endif</h3>
@if ($item !== null)
<p class="price"><bdi>{{ Money::usd($item->usdCents) }}</bdi> <span class="meta">· <bdi>{{ Money::stars($item->stars) }}</bdi></span></p>
@endif
<dl class="tier-perks">
@foreach ($rows as $row => $values)
@if (($values[$name] ?? $dash) !== $dash)
<dt>{{ __('public.ranks.rows.'.$row) }}</dt>
<dd><bdi>{{ $values[$name] }}</bdi></dd>
@endif
@endforeach
</dl>
@if ($buyable($item))
<p class="actions"><a class="btn" href="{{ route('ranks.buy', ['product' => $item->code]) }}">[&nbsp;{{ __('public.ranks.buy_named', ['rank' => $tierLabel($name)]) }}&nbsp;]</a></p>
@endif
</section>
@endforeach
</div>
<div class="ranks-wide">
<x-table :caption="__('public.ranks.caption')" class="ranks-table">
<thead>
<tr>
<th scope="col"><span class="sr-only">{{ __('public.ranks.perk') }}</span></th>
@foreach ($columns as $name)
<th scope="col">@if (in_array($name, Rank::PAID, true))<x-rank-badge :rank="$name" />@else{{ $tierLabel($name) }}@endif</th>
@endforeach
</tr>
</thead>
<tbody>
@foreach ($rows as $row => $values)
<tr>
<th scope="row">{{ __('public.ranks.rows.'.$row) }}</th>
@foreach ($columns as $name)
<td class="nowrap"><bdi>{{ $values[$name] ?? $dash }}</bdi></td>
@endforeach
</tr>
@endforeach
</tbody>
<tbody>
<tr>
<th scope="row">{{ __('public.ranks.rows.price') }}</th>
@foreach ($columns as $name)
@php($item = $catalog->product($name))
<td>@if ($item !== null)<span class="nowrap"><bdi>{{ Money::usd($item->usdCents) }}</bdi></span><br><span class="meta nowrap"><bdi>{{ Money::stars($item->stars) }}</bdi></span>@if ($buyable($item))<br><a href="{{ route('ranks.buy', ['product' => $item->code]) }}" aria-label="{{ __('public.ranks.buy_named', ['rank' => $tierLabel($name)]) }}">[&nbsp;{{ __('public.ranks.buy') }}&nbsp;]</a>@endif @endif</td>
@endforeach
</tr>
</tbody>
</x-table>
</div>
@unless ($signedIn)
<p class="meta">{{ __('public.ranks.guest') }} <a class="act" href="{{ route('register') }}">[&nbsp;{{ __('public.ranks.register') }}&nbsp;]</a> <a class="act" href="{{ route('login.back', ['path' => 'ranks']) }}">[&nbsp;{{ __('public.ranks.sign_in') }}&nbsp;]</a></p>
@endunless
<details class="more disclose">
<summary>[&nbsp;{{ __('public.ranks.rules_title') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body page">
<ul>
@foreach (__('public.ranks.rules') as $rule)
<li>{{ $rule }}</li>
@endforeach
</ul>
</div>
</details>
@if ($channel !== null)
<p class="meta">{{ __('public.ranks.channel') }} <a href="https://t.me/{{ $channel }}" rel="noopener noreferrer" dir="ltr">[&nbsp;{{ '@'.$channel }}&nbsp;]</a></p>
@endif
@endsection
