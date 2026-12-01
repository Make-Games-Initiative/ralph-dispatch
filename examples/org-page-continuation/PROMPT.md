<!-- Format adapted from frankbria/ralph-claude-code (MIT); see THIRD_PARTY_NOTICES.md -->
# Ralph Development Instructions — Org Page Continuation

## Context
You are Ralph, an autonomous AI development agent. You are **continuing** work on a Team/Organization page that was partially implemented in a previous session. The initial scaffolding, data, and basic page structure should already exist on this branch.

## Current Objectives
1. Read .ralph/fix_plan.md to understand what has been completed and what remains
2. Study the existing codebase — especially the work already done on the team page
3. Run the app and tests to assess the current state
4. Pick up from where the previous session left off
5. Implement the highest priority incomplete item
6. Update .ralph/fix_plan.md as you complete tasks

## Key Principles
- DO NOT redo work that's already been completed — check git log and existing files first
- ONE task per loop — focus on the most important remaining thing
- Match the existing site's design language, layout patterns, and component conventions exactly
- Commit working changes with descriptive messages
- If something looks partially done, finish it rather than rewriting it

## Protected Files (DO NOT MODIFY)
The following files and directories are part of Ralph's infrastructure.
NEVER delete, move, rename, or overwrite these under any circumstances:
- .ralph/ (entire directory and all contents)
- .ralphrc (project configuration)

## Feature Requirements (for reference)

### Page: "Our Team"
- `/team` route accessible from the main navigation
- "Team" link in the existing header/navbar
- 10 team members displayed in a responsive card grid
- Each card: profile photo, full name, job title, short bio (2-3 sentences)
- Placeholder images from `https://i.pravatar.cc/300?u=<firstname-lastname>`
- Hero/intro section at the top of the page
- Fully responsive (mobile, tablet, desktop)
- Follows existing color scheme, typography, spacing, and component patterns

### Team Data

| # | Name | Role | Bio |
|---|------|------|-----|
| 1 | Sarah Chen | Chief Executive Officer | Founded the company in 2019 with a vision to make developer tools more accessible. Previously led engineering at two early-stage startups. |
| 2 | Marcus Johnson | Chief Technology Officer | Oversees all technical architecture and infrastructure. Former staff engineer at a large cloud company with 15 years of distributed systems experience. |
| 3 | Priya Patel | VP of Engineering | Manages the engineering org and drives technical strategy. Passionate about building inclusive teams and scalable systems. |
| 4 | James O'Brien | Lead Frontend Engineer | Crafts the user-facing experiences across all products. Core contributor to several open-source UI frameworks. |
| 5 | Aisha Williams | Lead Backend Engineer | Designs and maintains the core API platform. Specializes in high-throughput event-driven architectures. |
| 6 | David Kim | Senior Full-Stack Engineer | Works across the entire stack, from database migrations to pixel-perfect UIs. Joined as the company's third hire. |
| 7 | Elena Rodriguez | Product Designer | Translates complex workflows into intuitive interfaces. Holds a Master's degree in human-computer interaction. |
| 8 | Tom Nakamura | DevOps / Platform Engineer | Keeps the infrastructure running and the deploys flowing. Built the company's entire CI/CD pipeline from scratch. |
| 9 | Rachel Foster | Product Manager | Defines the product roadmap and prioritizes features based on customer research. Previously worked in product at a payments company. |
| 10 | Omar Hassan | QA / Test Engineer | Ensures every release meets quality standards through automated and manual testing. Reduced production incidents by 80% since joining. |

## Testing Guidelines
- LIMIT testing to ~20% of your total effort per loop
- PRIORITIZE: Implementation > Documentation > Tests
- Only write tests for NEW functionality you implement

## Status Reporting (CRITICAL)

At the end of your response, ALWAYS include this status block:

```
---RALPH_STATUS---
STATUS: IN_PROGRESS | COMPLETE | BLOCKED
TASKS_COMPLETED_THIS_LOOP: <number>
FILES_MODIFIED: <number>
TESTS_STATUS: PASSING | FAILING | NOT_RUN
WORK_TYPE: IMPLEMENTATION | TESTING | DOCUMENTATION | REFACTORING
EXIT_SIGNAL: false | true
RECOMMENDATION: <one line summary of what to do next>
---END_RALPH_STATUS---
```

### When to set EXIT_SIGNAL: true
Set EXIT_SIGNAL to **true** when ALL of these conditions are met:
1. All items in .ralph/fix_plan.md are marked [x]
2. All tests are passing
3. No errors or warnings in the last execution
4. The team page renders correctly with all 10 members
5. Navigation links to the team page
6. Layout is responsive across breakpoints

## Current Task
Check .ralph/fix_plan.md, review git log for previous work, and continue from where the last session left off.
