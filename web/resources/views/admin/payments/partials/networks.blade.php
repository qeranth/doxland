@use('App\View\Format')
@use('App\View\Networks')
@php
    $integrityTag = static fn (string $integrity): string => $integrity === 'ok' ? 'notice-ok' : 'tag-danger';
@endphp
@if ($networks !== [])
<x-table :rows="count($networks)" :caption="__('admin.payments.networks.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.payments.columns.network') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.switch') }}</th>
<th scope="col">{{ __('admin.payments.columns.receiving') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.integrity') }}</th>
@unless ($compact)
<th scope="col">{{ __('admin.payments.columns.assets') }}</th>
@endunless
</tr>
</thead>
<tbody>
@foreach ($networks as $network)
@php($integrity = $network->address?->integrity ?? $network->xpub?->integrity)
<tr>
<td class="nowrap" data-label="{{ __('admin.payments.columns.network') }}"><span class="v">{{ Networks::name($network->code) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.switch') }}"><span class="v">@if ($network->enabled)<span class="notice-ok">[&nbsp;{{ __('admin.payments.switch_states.on') }}&nbsp;]</span>@else<span class="meta">[&nbsp;{{ __('admin.payments.switch_states.off') }}&nbsp;]</span>@endif</span></td>
<td data-label="{{ __('admin.payments.columns.receiving') }}"><span class="v">@if ($network->address !== null)<code class="wrap-any">{{ $network->address->address }}</code><br><span class="meta">{{ __('admin.payments.networks.fingerprint') }} <code class="nowrap">{{ $network->address->fingerprint }}</code> · {{ __('admin.payments.networks.address_states.'.$network->address->state) }}</span>@elseif ($network->xpub !== null){{ __('admin.payments.networks.xpub') }} <code class="nowrap">{{ $network->xpub->fingerprint }}</code><br><span class="meta">{{ Format::rich('admin.payments.networks.gap', ['fraction' => Format::fraction($network->xpub->gapUsed, $network->xpub->gapLimit)]) }} · {{ __('admin.payments.networks.next_index', ['index' => Format::number($network->xpub->nextIndex)]) }}</span>@else<span class="meta">{{ __('admin.payments.networks.none') }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.integrity') }}"><span class="v">@if ($integrity !== null)<span class="{{ $integrityTag($integrity) }}">[&nbsp;{{ __('admin.payments.networks.integrity.'.$integrity) }}&nbsp;]</span>@else<span class="meta">-</span>@endif</span></td>
@unless ($compact)
<td data-label="{{ __('admin.payments.columns.assets') }}"><span class="v">@foreach ($network->assets as $asset)<span @class(['meta' => ! $asset->enabled])><span dir="ltr">{{ Networks::asset($asset->code) }}</span>@if ($asset->contract !== null) <code title="{{ $asset->contract }}">{{ mb_strlen($asset->contract) > 14 ? mb_substr($asset->contract, 0, 6).'…'.mb_substr($asset->contract, -6) : $asset->contract }}</code>@endif @unless ($asset->enabled)({{ __('admin.payments.switch_states.off') }})@endunless</span>{{ $loop->last ? '' : ' · ' }}@endforeach</span></td>
@endunless
</tr>
@if (! $compact && $network->retired !== [])
<tr class="sub">
<td aria-hidden="true"></td>
<td colspan="4" data-label="{{ __('admin.payments.networks.retired') }}"><span class="v"><span class="sr-only">{{ __('admin.payments.networks.retired') }}:</span> @foreach ($network->retired as $retired)<span>@if ($retired->address !== null)<code class="wrap-any">{{ $retired->address }}</code>@else{{ __('admin.payments.networks.xpub') }}@endif <code class="nowrap">{{ $retired->fingerprint }}</code>@if ($retired->integrity !== 'ok') <span class="tag-danger">[&nbsp;{{ __('admin.payments.networks.integrity.'.$retired->integrity) }}&nbsp;]</span>@endif @if ($retired->watchUntil !== null)<span class="meta">{{ Format::rich('admin.payments.networks.watched_until', ['time' => Format::timeTag($retired->watchUntil)]) }}</span>@endif</span>{{ $loop->last ? '' : ' · ' }}@endforeach</span></td>
</tr>
@endif
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.networks.empty') }}</p>
@endif
