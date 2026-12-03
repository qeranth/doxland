@use('App\View\Format')
@extends('layouts.site')
@php
    $hidden = $collection->status === 'hidden';
@endphp

@section('title', Format::cleanTitle($collection->title).' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'collections'])
<h3>{{ __('admin.collections.detail') }} <code class="id">{{ $collection->id }}</code></h3>
<p class="actions">@unless ($hidden)<a href="{{ route('collection.show', ['id' => $collection->id]) }}">[&nbsp;{{ __('admin.collections.public_link') }}&nbsp;]</a> @endunless<a href="{{ route('admin.users.show', ['username' => $collection->ownerName]) }}">[&nbsp;{{ __('admin.pastes.author_link', ['username' => $collection->ownerName]) }}&nbsp;]</a> <a href="#moderate">[&nbsp;{{ __('admin.pastes.moderate') }}&nbsp;]</a></p>
<x-table :caption="__('admin.collections.detail')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.collections.columns.title') }}</th><td><bdi>{{ Format::cleanTitle($collection->title) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.collections.columns.owner') }}</th><td><x-name :user="$collection->ownerRef ?? null" :name="$collection->ownerName" :rank="$collection->ownerRank" context="admin" /></td></tr>
<tr><th scope="row">{{ __('admin.collections.columns.status') }}</th><td><span @class(['tag-danger' => $hidden])>{{ __('admin.collections.statuses.'.$collection->status) }}</span> <span class="meta">·</span> {{ __('public.visibility.'.$collection->visibility) }}</td></tr>
<tr><th scope="row">{{ __('admin.collections.columns.items') }}</th><td>{{ Format::number($collection->items) }}</td></tr>
<tr><th scope="row">{{ __('admin.collections.columns.created') }}</th><td>{{ Format::timeTag($collection->createdAt) }}</td></tr>
<tr><th scope="row">{{ __('admin.collections.columns.updated') }}</th><td>{{ Format::timeTag($collection->updatedAt) }}</td></tr>
@if ($collection->statusChangedAt !== null)
<tr><th scope="row">{{ __('admin.collections.columns.changed') }}</th><td>{{ Format::timeTag($collection->statusChangedAt) }}</td></tr>
@endif
<tr><th scope="row">{{ __('admin.collections.columns.description') }}</th><td>@if ($collection->description === '')<span class="meta">-</span>@else<div class="pre-wrap" dir="auto">{{ $collection->description }}</div>@endif</td></tr>
</tbody>
</x-table>
<h3>{{ __('admin.collections.items') }}</h3>
@include('collection.partials.items', ['items' => $items, 'manage' => false, 'staff' => true])
@include('collection.partials.pager', ['previous' => $previous, 'next' => $next])
<h3>{{ __('admin.collections.reports') }} ({{ Format::number(count($reports)) }})</h3>
@include('admin.partials.report-rows', ['reports' => $reports])
@include('admin.partials.notes', ['notes' => $notes, 'noteTarget' => route('admin.collections.notes', ['id' => $collection->id])])
<fieldset class="zone" id="moderate">
<legend><h3>{{ __('admin.pastes.moderate') }}</h3></legend>
<p class="hint">{{ __('admin.collections.moderate_hint') }}</p>
<form method="post" action="{{ route('admin.collections.moderate', ['id' => $collection->id, 'action' => $hidden ? 'restore' : 'hide']) }}" class="pform">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'collection'])
<div class="after acts">
@foreach ($actions as $act)
<x-button :danger="$act === 'remove'" formaction="{{ ($act === 'remove' ? route('admin.collections.remove', ['id' => $collection->id]) : route('admin.collections.moderate', ['id' => $collection->id, 'action' => $act])) }}" data-confirm="{{ __('admin.collections.confirm_'.$act, ['id' => $collection->id]) }}">{{ __('admin.collections.'.$act) }}</x-button>
@endforeach
</div>
</div>
</form>
<p class="hint">{{ __('admin.collections.remove_hint') }}</p>
</fieldset>
</div>
@endsection
