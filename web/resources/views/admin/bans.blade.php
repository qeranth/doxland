@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.bans.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'bans'])
<h3>{{ __('admin.bans.title') }}</h3>
<p>{{ __('admin.bans.text') }}</p>
@if ($bans !== [])
<x-table :rows="count($bans)" :caption="__('admin.bans.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.bans.columns.kind') }}</th>
<th scope="col" class="shrink">{{ __('admin.bans.columns.subject') }}</th>
<th scope="col">{{ __('admin.bans.columns.reason') }}</th>
<th scope="col" class="shrink">{{ __('admin.bans.columns.created') }}</th>
<th scope="col" class="shrink">{{ __('admin.bans.columns.expires') }}</th>
<th scope="col" class="shrink">{{ __('admin.bans.columns.actions') }}</th>
</tr>
</thead>
<tbody>
@foreach ($bans as $ban)
@php
    $name = $ban->kind === 'user' && is_string($names[$ban->subject] ?? null) ? $names[$ban->subject] : null;
    $short = mb_strlen($ban->subject) > 12 ? mb_substr($ban->subject, 0, 12).'…' : $ban->subject;
    $label = $name ?? mb_substr($ban->subject, 0, 12);
@endphp
<tr>
<td class="nowrap" data-label="{{ __('admin.bans.columns.kind') }}"><span class="v">{{ __('admin.bans.kinds.'.$ban->kind) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.bans.columns.subject') }}"><span class="v">@if ($name !== null)<x-name :name="$name" context="admin" />@else<code dir="ltr" title="{{ $ban->subject }}">{{ $short }}</code>@endif</span></td>
<td data-label="{{ __('admin.bans.columns.reason') }}"><span class="v"><span class="clip" title="{{ $ban->reason }}"><bdi>{{ $ban->reason }}</bdi></span></span></td>
<td class="nowrap" data-label="{{ __('admin.bans.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($ban->createdAt) }}">{{ Format::time($ban->createdAt) }}</time></span></td>
<td class="nowrap" data-label="{{ __('admin.bans.columns.expires') }}"><span class="v">@if ($ban->expiresAt !== null)<time datetime="{{ Format::iso($ban->expiresAt) }}">{{ Format::time($ban->expiresAt) }}</time>@else<span class="tag-danger">{{ __('admin.bans.permanent') }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.bans.columns.actions') }}">
<div class="v"><form method="post" action="{{ route('admin.bans.lift', ['uuid' => $ban->id]) }}" class="inline-act">
@csrf
<input type="text" name="reason" size="14" required maxlength="500" autocomplete="off" aria-label="{{ __('admin.bans.lift_reason', ['subject' => $label]) }}" placeholder="{{ __('admin.common.reason') }}">
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm_short') }}</label>
<button type="submit" class="linkish" data-confirm="{{ __('admin.bans.lift_confirm', ['subject' => $label]) }}">[&nbsp;{{ __('admin.bans.lift') }}&nbsp;]</button>
</form></div>
</td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.bans.none') }}</p>
@endif
<x-pager :next="$next" />
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
</div>
@endsection
