@extends('layouts.site')

@section('title', __('account.pastes.title'))

@section('modules', 'account')

@section('content')
@include('account.partials.keyring-island')
<div class="panel">
@include('account.partials.head', ['section' => 'pastes'])
@include('account.partials.pastes-tabs', ['current' => 'pastes'])
@if ($pastes === [])
<x-empty :text="__('account.pastes.empty')" :action="['label' => __('account.pastes.new'), 'url' => route('paste.new')]" />
@else
<x-panel.own-pastes :pastes="$pastes" :label="__('account.pastes.label')" />
@endif
<x-pager :next="$next" :first="$first ? null : route('account.pastes')" />
</div>
@endsection
