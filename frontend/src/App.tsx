import { Routes, Route, Navigate } from 'react-router-dom'
import { TooltipProvider } from '@/components/ui/tooltip'
import { Toaster } from '@/components/ui/sonner'
import { Layout } from '@/components/layout/Layout'
import { TableView } from '@/routes/TableView'
import { ActivityView } from '@/routes/ActivityView'
import { ApprovalsView } from '@/routes/ApprovalsView'
import { QualityView } from '@/routes/QualityView'

function App() {
  return (
    <TooltipProvider>
      <Layout>
        <Routes>
          <Route path="/" element={<Navigate to="/t/design-zones" replace />} />
          <Route path="/t/:slug" element={<TableView />} />
          <Route path="/activity" element={<ActivityView />} />
          <Route path="/approvals" element={<ApprovalsView />} />
          <Route path="/quality" element={<QualityView />} />
        </Routes>
      </Layout>
      <Toaster />
    </TooltipProvider>
  )
}

export default App
