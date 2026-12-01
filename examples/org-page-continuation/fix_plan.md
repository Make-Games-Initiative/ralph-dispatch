<!-- Format adapted from frankbria/ralph-claude-code (MIT); see THIRD_PARTY_NOTICES.md -->
# Ralph Fix Plan — Org Page Continuation

## Completed (previous session)
- [x] Project initialization
- [x] Analyze existing codebase: identify framework, routing, styling approach, and component patterns
- [x] Create team member data file with all 10 employees (name, role, bio, image URL)
- [x] Create reusable team member card component matching existing site style
- [x] Create the Team page with hero section and card grid layout

## High Priority
- [ ] Add "Team" link to existing navigation/header component
- [ ] Ensure responsive layout works across mobile (1 col), tablet (2 col), and desktop (3 col) breakpoints
- [ ] Verify styling consistency with existing pages (colors, typography, spacing, border radius, shadows)

## Medium Priority
- [ ] Add hover/interaction states to team cards consistent with site patterns (scale, shadow, transition)
- [ ] Verify all 10 team member cards render with correct data (name, role, bio, photo)
- [ ] Ensure placeholder images load correctly from pravatar.cc

## Low Priority
- [ ] Add basic tests for the team page route and card component rendering
- [ ] Verify no build errors or console warnings
- [ ] Check accessibility basics (alt text on images, semantic HTML, heading hierarchy)

## Notes
- Previous session built the initial page and components — focus on polish and integration
- The nav link is the most critical remaining item (page exists but isn't reachable)
- Use `https://i.pravatar.cc/300?u=<firstname-lastname>` for placeholder photos
- Grid layout target: 3 columns desktop, 2 tablet, 1 mobile
- Update this file after completing each task
