@use('App\View\Mentions')
@props(['comment', 'paste', 'viewer', 'formToken' => null, 'canReact' => false, 'premium' => false])
@php
    $commentDepth = max(0, min(3, (int) $comment->depth));
    $commentSealed = $comment->envelope !== null;
    $commentOwn = auth()->id() === $comment->authorId;
    $commentReplies = $viewer->canComment && $commentDepth < 3 && $comment->status === 'visible' && $paste->commentsEnabled;
    $commentKeep = $paste->encrypted;
@endphp
<article class="comment depth-{{ $commentDepth }}" id="c-{{ $comment->id }}">
<p class="c-head"><x-name :user="$comment->authorRef ?? null" :name="$comment->authorName" :rank="$comment->authorRank" /> <span aria-hidden="true">·</span> <x-when :at="$comment->createdAt" :focus="true" />@if ($comment->status === 'hidden') <span class="tag-danger">[{{ __('public.comments.hidden') }}]</span>@endif</p>
@if ($commentSealed)
<div class="c-body sealed" dir="auto" data-e2e-comment="{{ $comment->id }}" data-user-content>{{ __('public.comments.encrypted') }}</div>
@else
<div class="c-body" dir="auto" data-user-content>{{ Mentions::html($comment->body, $comment->mentions) }}</div>
@endif
<div class="c-acts">
@if (! $paste->encrypted && $comment->status === 'visible')
<x-reactions :target="'comment:'.$comment->id" :url="url('/comments/'.$comment->id.'/react')" :counts="$comment->reactions?->counts ?? []" :mine="$comment->reactions?->mine ?? []" :can="$canReact === true && ! $commentOwn" :premium="$premium" />
@endif
@if ($commentReplies)
<details class="reply">
<summary>[&nbsp;{{ __('public.comments.reply') }}&nbsp;]</summary>
@include('paste.partials.comment-form', ['formId' => 'reply-'.$comment->id, 'parent' => $comment, 'formToken' => $formToken, 'primary' => false])
</details>
@endif
<x-menu label="…" :hint="__('public.comments.menu')" class="c-menu">
@if ($commentOwn)
<li><form method="post" action="{{ route('comment.destroy', ['uuid' => $comment->id]) }}" @if ($commentKeep) data-keep-fragment @endif>@csrf<input type="hidden" name="paste_id" value="{{ $paste->id }}"><button type="submit" class="linkish danger" data-confirm="{{ __('public.comments.confirm_delete') }}">{{ __('public.actions.delete') }}</button></form></li>
@else
<li><a href="{{ route('comment.report', ['id' => $paste->id, 'uuid' => $comment->id]) }}" @if ($commentKeep) data-keep-fragment @endif>{{ __('public.actions.report') }}</a></li>
@endif
</x-menu>
</div>
</article>
