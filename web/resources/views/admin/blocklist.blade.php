@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.blocklist.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'blocklist'])
<h3>{{ __('admin.blocklist.title') }}</h3>
<p>{{ __('admin.blocklist.text') }}</p>
@if ($entries !== [])
<x-table :rows="count($entries)" :caption="__('admin.blocklist.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.blocklist.columns.kind') }}</th>
<th scope="col">{{ __('admin.blocklist.columns.hash') }}</th>
<th scope="col">{{ __('admin.blocklist.columns.reason') }}</th>
<th scope="col" class="shrink">{{ __('admin.blocklist.columns.source') }}</th>
<th scope="col" class="shrink">{{ __('admin.blocklist.columns.created') }}</th>
<th scope="col" class="shrink">{{ __('admin.blocklist.columns.actions') }}</th>
</tr>
</thead>
<tbody>
@foreach ($entries as $entry)
<tr>
<td class="nowrap" data-label="{{ __('admin.blocklist.columns.kind') }}"><span class="v"><span @class(['tag-danger' => $entry->kind === 'exact'])>{{ __('admin.blocklist.kinds.'.$entry->kind) }}</span></span></td>
<td data-label="{{ __('admin.blocklist.columns.hash') }}"><span class="v"><code class="clip hash" dir="ltr" title="{{ $entry->hash }}">{{ $entry->hash }}</code></span></td>
<td data-label="{{ __('admin.blocklist.columns.reason') }}"><span class="v"><span class="clip" title="{{ $entry->reason }}"><bdi>{{ $entry->reason }}</bdi></span></span></td>
<td class="nowrap" data-label="{{ __('admin.blocklist.columns.source') }}"><span class="v">@if ($entry->sourcePaste !== null)<a href="{{ route('admin.pastes.show', ['id' => $entry->sourcePaste]) }}"><code>{{ $entry->sourcePaste }}</code></a>@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.blocklist.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($entry->createdAt) }}">{{ Format::time($entry->createdAt) }}</time></span></td>
<td class="nowrap" data-label="{{ __('admin.blocklist.columns.actions') }}">
<div class="v"><form method="post" action="{{ route('admin.blocklist.destroy', ['uuid' => $entry->id]) }}" class="inline-act">
@csrf
<input type="text" name="reason" size="14" required maxlength="500" autocomplete="off" aria-label="{{ __('admin.blocklist.remove_reason', ['hash' => substr($entry->hash, 0, 12)]) }}" placeholder="{{ __('admin.common.reason') }}">
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm_short') }}</label>
<button type="submit" class="linkish danger" data-confirm="{{ __('admin.blocklist.remove_confirm', ['hash' => substr($entry->hash, 0, 12)]) }}">[&nbsp;{{ __('admin.blocklist.remove') }}&nbsp;]</button>
</form></div>
</td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.blocklist.none') }}</p>
@endif
<x-pager :next="$next" />
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.blocklist.add') }}</h3></legend>
<form method="post" action="{{ route('admin.blocklist.store') }}" class="pform">
@csrf
<div class="fields">
<label for="kind">{{ __('admin.blocklist.kind') }}</label>
<div class="ctl">
<span class="select"><select id="kind" name="kind" aria-describedby="kind-hint">
@foreach ($kinds as $kind)
<option value="{{ $kind }}">{{ __('admin.blocklist.kinds.'.$kind) }}</option>
@endforeach
</select></span>
<span class="hint" id="kind-hint">{{ __('admin.blocklist.kind_hint') }}</span>
</div>
<label for="hash">{{ __('admin.blocklist.hash') }}</label>
<div class="ctl">
<input type="text" id="hash" name="hash" required minlength="64" maxlength="64" pattern="[0-9a-fA-F]{64}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" aria-describedby="hash-hint">
<span class="hint" id="hash-hint">{{ __('admin.blocklist.hash_hint') }}</span>
</div>
@include('admin.partials.reason', ['prefix' => 'block'])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.blocklist.submit_confirm') }}">{{ __('admin.blocklist.submit') }}</x-button></div>
</div>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
</form>
</fieldset>
</div>
@endsection
