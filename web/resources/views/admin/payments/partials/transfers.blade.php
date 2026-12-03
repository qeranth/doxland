@use('App\View\Format')
@use('App\View\Money')
@use('App\View\Networks')
@if ($transfers !== [])
<x-table :rows="count($transfers)" :caption="__('admin.payments.transfers.title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.payments.columns.tx') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.amount') }}</th>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.value') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.confirmations') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.seen') }}</th>
</tr>
</thead>
<tbody>
@foreach ($transfers as $transfer)
<tr>
<td data-label="{{ __('admin.payments.columns.tx') }}"><span class="v"><code class="wrap-any">{{ $transfer->txid }}</code></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.amount') }}"><span class="v" dir="ltr"><code>{{ Money::amountText($transfer->amountText) }}</code> {{ Networks::asset($asset) }}</span></td>
<td class="num nowrap" data-label="{{ __('admin.payments.columns.value') }}"><span class="v">@if ($transfer->valueCents !== null)<bdi>{{ Money::usd($transfer->valueCents) }}</bdi>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.state') }}"><span class="v"><span @class(['tag-danger' => in_array($transfer->state, ['orphaned', 'reversed'], true)])>{{ __('public.order.transfer_states.'.$transfer->state) }}</span></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.confirmations') }}"><span class="v">{{ Format::fraction($transfer->confirmations, $transfer->needed) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.seen') }}"><span class="v"><time datetime="{{ Format::iso($transfer->firstSeenAt) }}" title="{{ Format::timeUtc($transfer->firstSeenAt) }}">{{ Format::time($transfer->firstSeenAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.transfers.none_for_invoice') }}</p>
@endif
