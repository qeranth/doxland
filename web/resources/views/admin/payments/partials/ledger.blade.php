@use('App\View\Format')
@use('App\View\Money')
@if ($transactions !== [])
<x-table :rows="count($transactions)" :caption="__('admin.payments.ledger.title')" class="stack audit">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.payments.columns.id') }}</th>
<th scope="col">{{ __('admin.payments.columns.kind') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.ref') }}</th>
<th scope="col" class="shrink">{{ __('admin.payments.columns.created') }}</th>
</tr>
</thead>
@foreach ($transactions as $txn)
<tbody>
<tr>
<td class="num" data-label="{{ __('admin.payments.columns.id') }}"><span class="v">{{ Format::number($txn->id) }}</span></td>
<td data-label="{{ __('admin.payments.columns.kind') }}"><span class="v"><code>{{ $txn->kind }}</code> <span class="meta">{{ __('admin.payments.ledger.kinds.'.$txn->kind) }}</span></span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.ref') }}"><span class="v">@if ($txn->orderRef !== null)<a href="{{ url('/admin/payments/orders/'.rawurlencode($txn->orderRef)) }}"><code>{{ Money::ref($txn->orderRef) }}</code></a>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.payments.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($txn->createdAt) }}" title="{{ Format::timeUtc($txn->createdAt) }}">{{ Format::time($txn->createdAt) }}</time></span></td>
</tr>
@foreach ($txn->entries as $entry)
<tr class="sub">
<td aria-hidden="true"></td>
<td colspan="3" data-label="{{ $entry->amount > 0 ? __('admin.payments.ledger.debit') : __('admin.payments.ledger.credit') }}"><span class="v"><span class="nowrap">{{ $entry->amount > 0 ? __('admin.payments.ledger.debit_short') : __('admin.payments.ledger.credit_short') }}</span> <code class="wrap-any">{{ $entry->account }}</code> <bdi class="nowrap">{{ $entry->currency === 'XTR' ? Money::stars(abs($entry->amount)) : Money::usd(abs($entry->amount)) }}</bdi></span></td>
</tr>
@endforeach
</tbody>
@endforeach
</x-table>
@else
<p class="empty-box">{{ __('admin.payments.ledger.none') }}</p>
@endif
