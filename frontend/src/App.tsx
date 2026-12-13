import { Routes, Route, Navigate } from 'react-router-dom'
import { TooltipProvider } from '@/components/ui/tooltip'
import { Toaster } from '@/components/ui/sonner'
import { Layout } from '@/components/layout/Layout'
import { TableView } from '@/routes/TableView'
import { ActivityView } from '@/routes/ActivityView'
import { ApprovalsView } from '@/routes/ApprovalsView'
import { ApprovalFlowsView } from '@/routes/ApprovalFlowsView'
import { ApprovalReviewView } from '@/routes/ApprovalReviewView'
import { DesignReviewView } from '@/routes/DesignReviewView'
import { QualityView } from '@/routes/QualityView'
import { BaselinesView } from '@/routes/BaselinesView'
import { BaselineView } from '@/routes/BaselineView'
import { GraphView } from '@/routes/GraphView'
import { ImpactView } from '@/routes/ImpactView'
import { SharedDashboardsView } from '@/routes/SharedDashboardsView'
import { SharedDashboardView } from '@/routes/SharedDashboardView'
import { MyWorkView } from '@/routes/MyWorkView'
import { GroupsView } from '@/routes/GroupsView'
import { SharedReportView } from '@/routes/SharedReportView'

function App() {
  return (
    <TooltipProvider>
      <Layout>
        <Routes>
          <Route path="/" element={<Navigate to="/my-work" replace />} />
          <Route path="/my-work" element={<MyWorkView />} />
          <Route path="/groups" element={<GroupsView />} />
          <Route path="/t/:slug" element={<TableView />} />
          <Route path="/activity" element={<ActivityView />} />
          <Route path="/approvals" element={<ApprovalsView />} />
          <Route path="/approvals/flows" element={<ApprovalFlowsView />} />
          <Route path="/approvals/review/:itemId" element={<ApprovalReviewView />} />
          <Route path="/design-reviews/:id" element={<DesignReviewView />} />
          <Route path="/quality" element={<QualityView />} />
          <Route path="/baselines" element={<BaselinesView />} />
          <Route path="/baselines/:id" element={<BaselineView />} />
          <Route path="/graph" element={<GraphView />} />
          <Route path="/impact" element={<ImpactView />} />
          <Route path="/dashboards" element={<SharedDashboardsView />} />
          <Route path="/dashboards/:id" element={<SharedDashboardView />} />
          <Route path="/dashboards/:id/reports/:snapshotId" element={<SharedReportView />} />
        </Routes>
      </Layout>
      <Toaster />
    </TooltipProvider>
  )
}

export default App
